# EDITORIAL-PG-DIAG — issue #886 (evidence only; do not merge)

The exact test unavailable_and_duplicate_assignments_do_not_starve_the_next_eligible_book
failed at the second live_cards read in REC run 48567851556 (job 149227439205).
PG logged statement timeout; two parallel workers subsequently could not map
dynamic shared memory. The test passed in #1735's synchronized acceptance.
This does not establish a root cause or rule out an intermittent production risk.

This temporary diagnostic appends a separately guarded job to REC acceptance.
Existing jobs and application sources/tests/migrations/lockfiles remain unchanged.
PG18, same service configuration, Rust 1.100.1, real locked migrations twice.
Each trial clones a fresh migrated tor_ci template: original small schema or
10,000 additional eligible basic public books, verified against the actual view.
Five trials per profile in alternating order; exactly the unchanged original
128-duplicate scenario, including both ACL/dedup/next-book assertions.
One additional auto_explain ANALYZE/BUFFERS pass per profile, separate from timings.
The actual repository enforces 750 ms statement_timeout and 75 ms lock_timeout
throughout; no timeout, query, planner or test assertion changes.
Statement-duration logging itself has overhead; this is a controlled comparison,
not uninstrumented production latency. Whole test elapsed includes 258 campaign
setup operations and is not request latency. Report actual execute durations
separately, sample sizes and failures; p95/p99 only descriptive if reported.
Auto_explain records completed reads, not a plan for a canceled query. Preserve
timeout and worker errors separately, don't infer the failing plan from a
successful one. No retries within a trial. Failed tests fail the diagnostic
even if a later trial passes. Missing expected logs/plans fail evidence.
The job uses only synthetic loopback PostgreSQL, checks database and app role,
keeps raw logs in runner temp and uploads only selected query/error evidence,
test output and provenance. Parameter logging disabled. No external PG/S3/VPS.
Do not merge this diagnostic branch; retain the resulting artifact and follow up
on #886 with a separate bounded fix only if evidence justifies it.

## Launch correction

The initial REC diagnostic job was not scheduled on #1747 head
3d15ad0c; ordinary Integration CI 48682056720 passed 25/25, but no
reproduction artifact exists. Restore the original REC workflow
exactly. Move only the temporary same-repository, branch-guarded
job into the unconditional TOR Integration CI workflow, whose
PR event is confirmed to run. The normal required suites,
selection, manual wrappers and ci-required gate are untouched.
The architecture witness explicitly accounts for the one extra
job on this non-mergeable evidence branch. The diagnostic remains
independent of ci-required: failure is evidence, not permission to
weaken mandatory gates or merge this branch. No app, SQL or test
fixture changes. Reconcile accepted main 98da087e, four independent
fuzz-review files; all original diagnostic script blobs retained.
