# FUZZ-10A: direct purchase entitlement

Source base 66e32dce8870ecb21eb5f9b98bba35eca60a623b. Add one coverage-guided target to the
existing libFuzzer workspace. The real commerce decision receives synthetic
authoritative records; the independent 32-entry table checks exact precedence
and exact pinned edition. The release control enumerates 320 record cases
and absent-record checks. This is a pure policy test, not proof of DB or
HTTP authority. It does not call SQL, S3, or external services.

The existing smoke budget is unchanged. The isolated lock gains the
commerce package using already present dependency versions; cargo metadata
--locked and the real fuzz build must verify this proposal. No production
dependencies, runtime source, or deployment changes. Existing global
coverage work may touch the workflow; reconcile both path filters without
discarding changes before acceptance. No claim of passing or measured
coverage until CI completes. Account validation, session lifecycle, other
entitlement sources, and concurrency remain separate FUZZ-10/14 work.
