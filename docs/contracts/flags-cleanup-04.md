# FLAGS-CLEANUP-04: PACK candidate worker as a dependency

The three background stages are intentionally distinct:
- Planner: scans eligible SINGLE placements and queues candidate work.
- Candidate worker: creates and proves immutable PACK candidates.
- Activation: changes active placements only after the existing fenced proof.

An explicit planner or activation request already requires the candidate
worker. If its switch is omitted, infer that prerequisite. Explicit
worker=0 remains an incompatible dependent configuration. No inferred
planning, activation, PACK-reader admission or direct import. The
standalone candidate worker can still drain existing jobs without
starting the planner or changing active placements.

The production guard now rejects structurally incomplete PACK profiles
before launching the binary (required FREE bucket, existing origin
validation, reader opt-in for activation and contradictory worker stop).
The runtime still verifies authenticated PostgreSQL, build features,
private provider and required schema. Existing proof/fencing, worker
limits and independent rollback boundaries are untouched.

This reduces mandatory assignments for a full PACK migration profile
by one: reader + planner + cutover rather than reader + worker +
planner + cutover. No physical flag deletion. The other migration
controls are not obsolete by code inspection alone: live inventory
must prove no remaining SINGLE sources and verified historical versions
before any read-path or migration controls can retire. New imports
retain their explicit PACK-direct decision.

Tests: 16 selector combinations, 32 runtime readiness/reader combinations
under s3-free, 24 actual VPS-guard combinations and missing-provider
negative controls. Existing real PG/MinIO integration remains required.
No production config change, migration, deletion, external provider
operation or deployment. Test-only CI results are not a live-storage
retirement certificate.
