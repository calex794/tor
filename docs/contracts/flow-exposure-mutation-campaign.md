# FLOW-QUALITY-05C — exposure counters and coverage mutation campaign

Depends on the reading mutation harness. Adds eight mutations to actual report.rs aggregate SQL and six to health/read.rs interval SQL. No production source changes are committed. The two existing independent oracles receive explicit assertion messages so only mismatches at those assertions count as kills.

Each campaign runs in its own CI matrix job with its own PostgreSQL 18 instance, migration bootstrap, disposable worktree and clean pre/post baseline. All anchors must be unique. A compilation failure, setup panic, or unrelated assertion remains INVALID. A passing mutant remains SURVIVED. The prior 10/10 reading result belongs to commit 5ee1ff48; this stacked change and its 14 new mutants require fresh CI.

Offline checks: `python3 scripts/ci/flow-reading-mutations.py --check --campaign exposure-counters` and the corresponding `exposure-health` invocation. Use the same switch without --check only in the isolated CI environment.

The counter campaign doubles each of six independently recorded counters or drops the surface/editorial predicate. The coverage campaign shortens the proof tail by one millisecond, ignores unresolved epochs or uncertainty, suppresses known loss, incorrectly intersects failure flags, and requires retired epochs to confirm beyond their witnessed end.
