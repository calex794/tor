# PERF-STATIC-02 — structural advisory pilot

Run inside the existing PERF-STATIC workflow on the identical immutable crate
source snapshot used by Cargo-perf. The ast-grep version and release SHA-256
are pinned; the executable sees only read-only source/rules, has no network,
and is bounded to 2 CPUs and 2 GiB. No build, product change, DB, S3, or VPS
access. Both raw reports are retained and labeled separately.

Five narrow syntax rules target explicit SQLx constructors, awaited S3 SDK or
TOR storage-port names in loops, explicit Tokio spawn in loops, explicit
unbounded mpsc, and explicit blocking std calls in async bodies.

SQL constructor counts are not database round trips. Storage-port names are
not resolved types, and a spawn may already have admission control. No
interprocedural call graph, import/alias resolution, macro expansion, or
runtime cost measurement. The blocking rule stops at closures/function
boundaries; it intentionally misses some async closures and indirect calls.
The snapshot includes inline unit tests; classify them during review. These
are hypotheses, not a blocking regression baseline.

Positive fixture: eight exact expected findings. Negative fixture includes
SQLx bind/status, bounded channels, synchronous helpers, offloaded file I/O,
async sleep, and calls outside loops. Validate actual scan file/rule counts,
JSON schema, exact controls, no duplicate ranges, and input membership.
Incomplete scans fail the pilot, not production release acceptance. Never
suppress broad method names globally or apply automatic fixes.

## PERF-STATIC-11a — automatic advisory delta

Same-repository PRs changing crate Rust source now run the existing
independent pilot. Compare the exact PR base (verified first parent of the
tested merge snapshot) and the merge snapshot with the same pinned
ast-grep binary, candidate rules and context rules. Both immutable input
manifests and full coverage are validated. Manual dispatch still produces
a single-revision report; it does not pretend to have a PR baseline.

For direct structural findings, compare multisets of
(rule, path, context classification, exact matched-source SHA-256).
Ignore absolute line offsets in identity; retain locations for review.
Moving an unchanged call within a file does not create a new finding,
but a path move, source formatting change, or context classification
change may appear as removed plus introduced. Multiple identical hits
are counted, not deduplicated. When indistinguishable hits remain, a
representative location is not proof of which occurrence changed.

Explicit test scopes and SQL iterator-once matches remain separate.
Unknown production reachability, alias/macro limitations and ambiguous
indirect name joins remain advisory. No automatic baseline suppression,
raw Cargo-perf gating, or numeric performance claim. Findings do not
fail the job; incomplete scan or invalid evidence does. The main release
acceptance remains independent. A future blocking rule requires reviewed
precision, regression fixtures and an explicit policy decision.
