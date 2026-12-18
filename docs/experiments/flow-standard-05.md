# FLOW-STANDARD-05 — restore the guest showcase without widening the pool

The preceding three-minute standalone run on cdad797a registered 180/180
pages and acknowledged 360/360 binary frames, with exact independently
counted compact aggregates (4140 opportunities/rendered, 1260 views),
zero legacy traffic/rows and no registration deadline. Real heartbeat
and crash/replay checks succeeded (1115 ms process readiness recovery).
The P95 home navigation was 228 ms, but the showcase was absent from all
180 pages. Acceptance correctly failed: this is not a comparable full
homepage performance result. Its PostgreSQL archive contains 193
statement timeouts from the mixed showcase query, and no global FLOW
signal statement timeouts. Intentional lock probes are separate.

A neutral guest uses three bounded ordered raw Book prefixes (at most
1024 raw rows each: newest, rotation after the pivot, wrap before pivot).
Only then are candidates checked through the same B-owned live discovery
view. All eligible live campaign IDs are excluded from organic positions,
including campaigns outside the selected editorial pool. Exclusions,
rotation, recent budget, final allocation and pacing remain unchanged.
The read-only RR snapshot includes both selection and hydration. A
full prefix with insufficient authorized candidates explicitly refuses
the shortcut; the original query is the exact fallback. Logged-in
selection and the indexed ranked route retain their existing policy.
No increase in statement deadline or pool size.

The real PostgreSQL regression compares all candidate fields and final
cards against the independent original query, and fills the raw recent
prefix with unreviewed books to test refusal rather than partial results.
The browser's mandatory populated-showcase criterion remains intact.
The new code still requires CI and a representative short run before
the standalone 30-minute acceptance. No production change.
