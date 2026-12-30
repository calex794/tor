# GLOBAL-05A: SQL application and infrastructure evidence

Reuse the existing PostgreSQL 18 migration contract; do not launch a second
database or rerun migrations. Opt in through the existing coverage branch
convention or the manual coverage input. Each successful apply call records
the exact ordered paths, after its last successful transaction. The collector
requires both fresh and retained-upgrade ledgers to equal the entire tracked
migration tree, validates source blobs and the merged-checkout SHA, and only
runs after all original migration and negative controls pass.

A migration receipt is NOT statement or stored routine coverage. It establishes
that migration files were applied, not that every trigger, function, guard or
business invariant was executed. SQL outside the migrations tree is explicitly
unmeasured until mapped to successful test evidence.

Every tracked SQL path and operator/tooling/CI/test-infrastructure path
(including scripts and deploy) is classified. Python AST and explicitly
declared shell and Node syntax are checked without executing source. A syntax
failure/unavailable checker remains visible; syntax success is not a functional
test. Other paths remain unresolved. No mixed-language percentage or new
deployment/runtime gate. No production changes, dependencies or credentials.

The next tranche must map SQL routines, triggers, constraints, fixtures and
infrastructure runtime contracts to actual evidence and close review gaps.
