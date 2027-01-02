# SEC-DASHBOARD-02 / S062 / #1189

Owner-approved scope (100 decisions, 7 packages). One Draft PR, no direct push to main, no VPS activation from PR. Base f32de21fcbddf0cde0f823dd81e343ce92f3ed6e. Extends #2170 and preserves all historical exports. Telegram delivery, scheduling recipients and bot runtime remain in Panda Bot PANDA-ADMIN-01 / F33, F34, F35, F41 and Core. No duplicate transport or sender.

## Approved decisions / acceptance

| IDs | Work package | Contract and acceptance |
| --- | --- | --- |
| 1–8 | A: UI | Eight server-rendered sections, default overview and rolling 24h, persist administrator's period/filter selection, check for new published snapshot each minute, manual reload reads only existing data; display Moscow time, storage and calendar calculations UTC; incident indicator on all tabs; aggregated CSV/JSON; no wrapped or jumping tabs. |
| 9–20 | B: Analytics | Presets 15m/1h/24h/7/30/90/365 days, custom retained range, automatic and manual grain, selectable metrics, equal preceding or manually selected comparable period, counts/shares/changes, point drill-down, hourly weekday heatmap, saved filters, gaps not zero, partial flags, zoom. Do not combine unique source counts or average P95. |
| 21–36 | C: Bot/geo | Reuse SEO verified-crawler mechanism when available; distinguish verified/claimed and AI crawlers; known crawler rankings; history by category, country and ASN; filter by country and ASN, network type and trustworthy operator name; local world map; EDGE blocks and rates by geography, unknown separate, exclude monitoring; no automatic network/country sanctions. |
| 37–50 | D: Fail2ban | Separate EDGE and jail observations; explicit jail allowlist; actual ban/unban/repeat/restore events, manual vs automatic only when supported, active count history, assigned duration and expected expiry by day, read-only effective settings, observed reason categories; no IP or ban/unban controls; preserve existing 1/7/30/90/365 policy. |
| 51–66 | E: Incidents | Persistent incident identity and transitions; information/low/medium/high/critical severity; deduplication, confirmed recovery only, manual acknowledgement, no manual close while active, admin-configured thresholds, baseline and seasonal comparison with sufficient samples and absolute minima, evidence, durations, temporary mute of noncritical presentation without suppressing collection, no automated enforcement, shared Panda event contract. |
| 67–84 | G: Storage | Quarter 30d/hour 90d/day 730d/month no age expiry; country/ASN/bot/Fail2ban history 730d; resolved incidents 365d, active until resolved. Incremental checkpointed reading, batched atomic aggregation, rotation/gzip, deduplication and bounded backfill; integrity and stale temporary cleanup; initial configurable 128 MiB cap, warn 80%/95%, resource bounds and collector duration; existing backup/verified recovery; backward compatibility; no heavy log access in web request. |
| 85–100 | H: Integration | Common versioned read model and incident events, scoped Panda service API (coordinate #2192 and #2194), no raw log access or dependency on Panda, compatible signed release storage upgrade/rollback; architecture, arithmetic, crash, rotation/corruption, load and real browser tests for eight sections. |

## Implementation order within the same PR

1. A: canonical navigation, separate sections of the existing validated read model; legacy views remain functional. Do not introduce placeholder metrics. First slice in this PR.
2. G/C/D: bounded persistent collector state and compatibility tests before introducing new history schema. Design checkpoints for file identity, position, partial lines and rotation; atomic advancement with aggregate commits, no guessed zero intervals. Separate exact counts and non-additive measurements. Keep legacy exports readable for rollback; use separate versioned state/exports and explicitly verify migration and restore. Measure storage growth, including private state and temporary files.
3. B: historical read model with range/grain selection, comparisons, charts, drill-down, heatmap and aggregate exports. UI never reads raw logs. Where a measurement is unavailable at the requested grain, show absence rather than extrapolate.
4. E: incident state machine, configurable thresholds, acknowledgement and mute behind live administrator authority, CSRF/Origin, audit and role recheck; alerting logic outside request path. Loss of source is not confirmed recovery. Existing detector and stable incident semantics shared with Panda.
5. H: integrate only reviewed scoped service routes/contracts, not a second bot API. When the relevant Panda PRs have merged, reuse their identity/scope/outbox interfaces. Coordinate SEO crawler proof with #2187; do not treat claimed user-agent as verified. No consumer dependency for admin page.
6. Final acceptance: architecture and privacy negative tests, PostgreSQL roles, session revocation, actual Chromium desktop/mobile with and without JS, eight tabs, exact range math, malformed input, rotation/restart/crash replay, storage quotas, upgrade/rollback on signed VM. Benchmark synthetic 10k/100k/1M/10M requests/day; report CPU, RAM, I/O, elapsed time, storage, request latency. Verify production collector/service status and metrics only after separately authorized deployment. Full exact-head CI before merge and main push CI before release.

## Guardrails

- SECURITY and EDGE overlap; never add them. GeoIP and behavior classifications are not proof of an attack, physical location or identity. Never expose raw IP, UA, query, token, or logs to UI/exports/Panda.
- Keep existing ERROR-TRACK; no second 404 collector. No additional sudo rule or web access to root collector, journal, socket or Fail2ban DB. No change to enforcement, no new bot infrastructure.
- Never sum non-additive distinct sources or percentiles. Top-N daily snapshots do not establish an exact monthly top-N ranking. Report omitted and unknown categories and coverage.
- No premature close of #1189, mark ready, merge, or live deployment. All unfinished decisions remain acceptance requirements, not claimed implemented.
