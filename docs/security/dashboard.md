# SEC-DASHBOARD — #1189, S062

First slice: existing administrator page /odmen/security/traffic?view=vps reads fixed, aggregate-only exports. Existing process and error views are retained. Windows are 15 minutes, 1 hour, 24 hours and 7 days. SECURITY and EDGE are not summed. Counts of requests by source behavior are not counts of attacks. Claimed crawlers are not verified.

## Deployment gate

Do not grant tor-web adm membership, access to the private report directory, root privileges or the Fail2ban socket. The existing signed companion installation updates the binary and report unit. The export directory is intentionally not provisioned automatically in this slice. An operator must admit a dedicated read-only group and verify existing directory ownership, path safety and service identity before enabling it. Suggested layout: root-owned /var/lib/tor-security-dashboard (0755), public child owned by tor-security with dedicated reader group and mode 2750; tor-web belongs only to the dedicated reader group. Export files are 0640. No Nginx alias. Restart web only during an authorized deployment to apply group membership. The service runs the fixed dashboard-export command with its existing unprivileged identity; if the export directory is absent, export fails independently. Verify systemd sandbox and actual permissions on a disposable VM first.

## Acceptance

- Validate exact signed companion deployment and actual systemd service invocation.
- Verify administrator 200, regular user 403, unauthenticated 401; no-store and noindex preserved.
- Synthetic paired logs: no overlapping sum, no invalid schema publication, no arbitrary label or IP leakage, stale and absent data correctly labeled.
- Measure CPU, disk and duration with the revised cadence before VPS rollout.
- Browser with JS disabled; verify original process and ERROR-TRACK views.

## Remaining scope

Historical disjoint buckets, bounded retention, Fail2ban read-only aggregate collector, chart and tab UX, dashboard landing summary, anomaly baselines, automatic provisioning and full VM/browser evidence are not implemented in this slice. Do not close #1189 or claim completion on merge. Do not deploy from PR.
