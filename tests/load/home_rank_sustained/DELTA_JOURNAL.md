# HOME-PERF-32: transactional delta journal (H05-A)

Evidence-only sibling of the HTTP experiment. #1856 currently running; do not modify it. No Rust cache change or deploy.

## Mechanism

Existing E1 epoch changes on all relevant projections, even order changes of a permanently held Book. Such an edit preserves current HTTP oracle membership, but is not representative of a genuine visible order change. Do not remove it from the acceptance workload simply to pass. Need both held/non-impacting edits and real visible mutations.

The prototype installs replacement bodies for the existing E1 trigger functions **after seeding a disposable PG18 database**, retaining the exact E1 changed projections, statement semantics, epoch update and atomic rollback. The original migration is unmodified. At each epoch increment append distinct affected book IDs with the same revision; old and new keys included for key moves. A single statement with >1024 keys or TRUNCATE records a global barrier (ID 0), never an unbounded per-row import journal. App role can read but cannot mutate journal/epoch or invoke privileged helper. This is a feasibility prototype, not migration ready for main.

## Read path

Read current token and journal in the same REPEATABLE READ transaction. Check time window, contiguous epoch coverage, no barrier and <=1024 distinct keys. Requery exact snapshot projection only for these IDs (missing rows delete cached entry); apply to temp numeric source cache. Compare every row and field against an independently reread full snapshot. If gap, time edge, barrier or excess keys: full capture required. Journal not an authorization cache; actual live ACL and hydration must remain unchanged.

100k and 1M fixture: 14 scenarios (metadata/no-op, held order, genuine order, hold/unhold, audience insert/delete, campaign priority, new/delete Book, rollback, repeated same key in one transaction, bulk barrier, recovery). Capture one EXPLAIN ANALYZE BUFFERS per original/full and applicable delta per case, same snapshot. Exact projection parity is required before interpreting timing. No HTTP, no capacity claim. Test uses fixed basic-access synthetic data and simulates cached source rows in PostgreSQL temp storage, not Rust generation arrays.

## Remaining design gates

- Gap/prune/retention high-water contract and bounded journal storage, role grants on fresh/upgrade, source mutations under all writers and overlapping commits/deadlock handling. The prototype does not implement retention or directly stress concurrent writers. Verify actual time edges, multi-statement total key limits, TRUNCATE and adversarial ACL.
- Incrementally update ordered/ranked structures without copying/sorting the whole catalogue. Current dense ordinals shift on insert/delete. Prefer stable Book IDs plus bounded copy-on-write ordered blocks/rank indexes; compare exact fixed-snapshot M9b and original SQL for all cohorts. Merely transferring fewer rows does not prove that rebuilding in memory is cheap.
- Refactor generation publication so the refresh lock does not unnecessarily block serving a still-valid generation. Never serve a generation whose revision/time window is invalid, even if selected live IDs happen to pass ACL; exact ranking must be preserved.
- Measure journal write amplification, delta SQL, rebuild/update cost, peak memory, cancellation, fallback, 5-minute FLOW-on mixed load. No change to existing production gates.
