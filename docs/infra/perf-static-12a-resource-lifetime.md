# PERF-STATIC-12a — resource lifetime inventory

The PERF-STATIC-11b scan (run 46474092354, artifact 15404757367)
reported 5 async client constructions, 11 synchronous-lock-shaped
calls, 0 loop spawn_blocking and 8 loop begin-like calls. Source review:
client initialization (S3 auxiliary, PAID/FREE startup), startup test,
and fresh submitted credentials in administrator S3 verification are
intentional. The lock-shaped calls are test fixtures. The 8 begin-like
calls are one owner-transfer test and per-event/per-subject bounded
transactions in social fanout/delivery and recommendation flow
maintenance/capture; their atomicity and privacy/lock ordering matter.
No production change is justified merely by these counts.
Clippy already runs with -D warnings on workspace and S3-enabled web
targets, including its type-aware await_holding_lock lint.

Extend the same pinned offline ast-grep workflow with three inventory
rules, not another scanner. Detect simple local bindings of begin/acquire
and lock/read/write-shaped calls, direct release statements, and awaits
within the nearest lexical block containing a matching binding.
Compare byte ranges and block identity, ignoring the binding's own
initializer await. A matching direct same-block drop/commit/rollback/
close before a later await ends that candidate interval. Nested blocks,
closures, async blocks and functions do not imply the same scope.
A conditional release in an inner block does not suppress an outer
candidate. Do not assume a release of a detected shadowed name also
releases the prior value.

Report any later same-block await for a lock-like binding; for a DB-like
binding, report explicit second acquisition, known external/storage-like
call shapes, Tokio sleep or spawn_blocking only. Normal SQL execution
and a resource's own completion are not targeted DB effects.
Classify explicit test scopes; retain paths, line numbers and match hashes.
Base and candidate scans use identical candidate rules, exact coverage and
source bytes; compare candidate multiplicities without line offsets.
Six precise positive pairs and negative examples (release, lexical scope,
nested future, ordinary SQL) must pass; raw inventory counts are checked.

This is not control-flow, borrow, move, drop, alias or type analysis.
A binding may not hold a resource; explicit releases can be ambiguous;
calls may consume/move values or have different semantics. Indirect
effects, macro expansion, nested-block awaits, destructuring, typed
aliases and complex acquisition/release forms can escape detection.
Neither absence nor presence proves safe resource lifetime. Review the
actual source and instrument contention before changing it. No schema,
production code, dependencies, gate or automatic fixes.
