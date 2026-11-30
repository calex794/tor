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
