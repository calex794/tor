# PERF-STATIC-19 — deterministic personal ranking

F-05 / S008 / REC-08; base f9c0d1296ac163230c2411723e0b1f8a753ab314.
Scope is the personal pairwise placement service, not global recommendation
scores or recommendation delivery. No route, database, authorization,
persisted state, comparison ID or limit change.

- Cache the string ID sort key once per row in sorted_ranks and tied groups
  instead of allocating it during every comparator/key invocation. Preserve
  Python's lexical BookReference order, including 10 before 2.
- Build a sorted, deduplicated vector of tier numbers when only their
  cardinality or insertion boundaries are needed; do not build and sort
  member-ID groups for validation or tier insertion.
- Generate positions in midpoint-distance order lazily (lower position wins
  equal distance). O(k log k) sorting and O(k) position storage become O(k)
  worst-case iteration and O(1) iterator storage; often only midpoint needed.
- Answer validates once and carries the selected group position from the
  same question selection. No redundant full grouping to recover that
  position. Skip writes the already canonical pair. Preserve all revision,
  comparison count, stale/exhausted, defer and resume behavior.
- Rebalance computes the insertion tier from the same origin and step
  that were assigned to the existing tiers, without regrouping ranks.
  All math remains bounded by the existing 500-book cap and checked
  original gap/edge logic.

Tests compare all small midpoint windows to the old sort, reference
question and skip order across tied groups and lexical IDs, 499 ranked
books plus a placing book, and rebalance ties/overflow edges. Existing
F-05 PostgreSQL/HTTP/browser tests remain required. This is a source-level
allocation/work reduction; cached keys themselves take O(n) temporary
space. No claim of measured speed or VPS throughput improvement.
