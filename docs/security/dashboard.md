# SEC-DASHBOARD — #1189, S062

Existing administrator page /odmen/security/traffic?view=vps reads fixed, aggregate-only exports. Existing process and error views are retained. Windows are 15 minutes, 1 hour, 24 hours and 7 days. SECURITY and EDGE are not summed. Counts of requests by source behavior are not counts of attacks. Claimed crawlers are not verified.

## Deployment gate

Do not grant the web identity adm membership, access to the private report directory, root privileges or the Fail2ban socket. The existing signed companion installation updates the binary and report unit. Normal signed V2 activation embeds the reviewed dashboard-ops.py source into the existing go-live script: before the ordinary web restart it prepares a dedicated tor-dashboard-read group, fixed directories and a narrow root-owned observer unit. The effective service user must be tor-web or legacy tor-deploy; any other account, unsafe ownership, symlink, conflicting group membership or unmanaged installation file is refused. No new sudo rule, receiver archive format or extra web restart. Recovery and staging do not provision. A failure is independently reported and does not roll back a healthy website.

The root-owned /var/lib/tor-security-dashboard has a public child owned by tor-security with the dedicated reader group and mode 2750, and a separate fail2ban child owned by root with reader group and mode 0750. Exports are 0640. No Nginx alias. The unprivileged report service can write only its public child, and the isolated root collector never writes there.

## Fail2ban

After web and HTTPS acceptance the signed activation enables tor-security-dashboard-fail2ban.timer (15-minute cadence), without enabling Fail2ban, changing jail settings, or triggering bans. Fixed read-only commands inspect tor-wordpress status and actual duration tickets. Raw address lists remain in the collector; only counts are exported. Active duration distribution is unavailable if the two observed address sets differ. The database query is read-only and uses only the validated default Fail2ban database path, retaining counts of the last 24 hours' recorded bans and records with bancount > 1, plus configured purge age when available. This is not a complete firewall audit; actual unban events are not reconstructed. If the database is unavailable the live counters remain usable; if the jail is unavailable the old report ages or the UI shows absence. Do not confuse cumulative jail counters with daily activity or sum ban events with EDGE requests.

## Acceptance

- Validate exact signed companion deployment and actual systemd service invocation.
- Verify administrator 200, regular user 403, unauthenticated 401; no-store and noindex preserved.
- Synthetic paired logs: no overlapping sum, no invalid schema publication, no arbitrary label or IP leakage, stale and absent data correctly labeled.
- Measure CPU, disk and duration with the revised cadence before VPS rollout.
- Browser with JS disabled; verify original process and ERROR-TRACK views.

## Calendar-day archive

After a 15-minute grace period, the collector independently analyzes the last completed UTC day using a half-open interval [00:00, next 00:00). The ordinary CLI still uses inclusive endpoints. Archive inputs are current logs and up to three prior rotations. Only compact numeric aggregates and quality flags are published in history.json; retention is 730 calendar days, not 730 arbitrary records. No summation of sliding windows or cross-day unique counts / p95. Missing days remain absent unless safely recovered from rotated logs. Once per hour the collector attempts at most one missing older day from the previous seven completed days, using at most eight rotations per log; only nonempty, matched, non-partial observations are admitted. It never writes an invented zero day. Invalid archive content is not overwritten. Individual day reports may be partial; matching observed aggregates do not prove complete logs. The history view uses the same administrator gate and works without JS.

## Additional history and administration overview

The same half-open UTC collector archives 15-minute intervals for 30 days and hourly intervals for 90 days, independently of daily snapshots. All three granularities have a 15-minute grace period. For short windows only current and one preceding rotation are used. A missing interval is shown as missing; existing snapshots are not reinterpreted from rolling reports. Archive files are bounded to 2 MiB each, separate from the 256 KiB rolling exports. The month view sums retained daily counts and takes the maximum daily RPM, never combines unique sources or latency percentiles. Closed month rollups are additionally retained in history-months.json without age-based expiry (maximum 4096 months and 2 MiB; refuse overflow rather than deleting old months). The monthly reader merges recent daily records by month, not by adding two copies of the same month. Each month shows observed versus expected calendar days. Adjacent equal-period comparisons require every bucket to be saved and not marked partial. A completed single-day view also compares against the median of at least seven of the previous fourteen days; the diagnostic thresholds are documented in the UI and never alter enforcement. The administrator landing page reads the sanitized daily snapshot and an independent Fail2ban snapshot within the existing optional-read budget, before the final live role revalidation. Both sources have separate freshness indicators; absence is not zero.

## Remaining scope

Sub-daily backfill, disk quota verification for stale temporary files, actual unban event history, complete chart and tab UX and full VM/browser evidence are not implemented in this slice. Do not close #1189 or claim completion on merge. Do not deploy from PR.
