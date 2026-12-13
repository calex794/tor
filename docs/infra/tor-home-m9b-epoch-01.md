# HOME-PERF-23a — production candidate-generation epoch (E1)

This is the schema-only part of M9b integration. Do not merge before the
combined runtime candidate and its acceptance are ready. Serving still uses
the original SQL and must not depend on this migration alone.

## Evidence and contract

Diagnostic #1808, run 49149401261, compared E0/E1 on 100k books and 10k
campaigns: 26 rollback cases, 4 lock probes, 1,200 committed writes.
At 10% relevant updates, 600 E0 revision increments versus 60 E1.
12-client committed writes/s: E0 831/872, E1 983/990; p95 23.594/22.000
ms versus 12.443/18.485 ms. These are isolated writer tests, not HTTP or VPS capacity.

Promote the measured transition-table symmetric differences into one
additive transactional migration. Books: identity, creation date, public
visibility/status, lifecycle, hold, deleted flag, access level. Audiences:
book identity and audience. Campaigns: identity, book, slot, status, start,
end and priority. Inserts/deletes/truncates invalidate conservatively.
Metadata, receipt and pacing target stay live. The epoch is not an ACL.
The app can read but must never mutate it or execute the trigger functions.

The fresh and upgrade migration smoke runs the actual installed triggers
and verifies role privileges (when the role exists), relevant/irrelevant
updates, campaign time edges and rollback. No diagnostic environment gate.

## Remaining promotion gates

- Audit the installed discovery view dependencies and the complete M9b
  selection/hydration contract; preserve the exact H0 query.
- Bounded generation refresh and memory, singleflight, no DB checkout
  while waiting, time-edge handling, live ACL and receipt verification.
  Fall back to the original live SQL on unavailable/oversized generation;
  never return stale or unauthorized cards.
- Exact fixed-snapshot allocation parity for real SQL rows, authenticated
  sessions, age grants, Hide, pacing, owner diversity and campaign receipts.
- Test simultaneous relevant writes, cross-table lock ordering, multirow
  imports, write amplification, long-running read/write and 1M books.
  E1 still serializes relevant writes on one row; no throughput claim for
  arbitrary write mixes. Test with the production role and grants.
- Plan DDL lock window and rollout; no VPS changes from this PR.

Do not merge the diagnostic branches #1808 or #1813.
