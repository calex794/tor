# FLOW-QUALITY-05A — closed reading mutation campaign

This is the first targeted SQL campaign, not an acceptance result. The independent retained-fact oracle now checks distinct unmatched UTC hours in addition to the counts. Completion quality follows current public catalogue scope; historical starts do not.

The ten checked-in mutations are applied separately to the actual SQL included by the production read port, in a detached disposable worktree. Run only on an isolated local migrated PostgreSQL tor_ci instance with the existing test role tor_app and fixture prerequisites. Never use a forwarded, shared, or production database.

Offline anchor validation: `python3 scripts/ci/flow-reading-mutations.py --check`.

Campaign: `FLOW_MUTATION_DISPOSABLE=1 python3 scripts/ci/flow-reading-mutations.py` with TEST_DATABASE_URL set by the disposable test environment. Use the same database initialization as the existing pg-reading-analytics job.

PASS means the exact clean oracle test ran and passed. KILLED means the exact test failed at an independent count or quality assertion. SURVIVED means the mutated test passed. INVALID means compilation, setup, timeout, unexpected panic, or missing test evidence; it never counts as KILLED. The clean test must pass again after restoration. Mutants are never committed. Do not merge until the new oracle passes exact-head CI and the mutation results are recorded; exposure, HTML, and delivery campaigns remain separate.

Dedicated path-filtered GitHub Actions workflow: `.github/workflows/flow-reading-mutations.yml`. It runs on the exact PR head with a separate PostgreSQL 18 service, read-only repository permissions, the existing database bootstrap script and two real migration passes. It validates both database URLs, all ten mutation anchors and eight offline classifier controls before running the campaign. Ordinary unrelated integration jobs do not execute the mutation campaign. The workflow does not confer acceptance until its actual result is recorded.
