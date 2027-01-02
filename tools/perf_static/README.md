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
independent pilot. Compare the actual first parent of the tested
two-parent merge snapshot and that merge snapshot with the same pinned
ast-grep binary, candidate rules and context rules. Require the checkout
to match SCAN_SHA and the second parent to match the event's PR head.
The event base may lag when main advances; record both event and actual
base in merge-parent-evidence.txt, but scan only the actual first parent.
The first-parent assertion, both immutable input manifests and full
coverage remain validated. Manual dispatch still produces a single-revision
report; it does not pretend to have a PR baseline. A depth-two checkout
is sufficient; no moving ref is resolved for either scan.

Observed in #1810, run 49137556228: SCAN_SHA 7f944b90 was a merge
of 87019268 into 11a0d61d, but the event base was bb892d8c. The old
equality assertion prevented all scans. The regression test constructs
an equivalent local Git graph and depth-two checkout and rejects a wrong
PR head, wrong checkout, malformed SHA and non-merge commit.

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

## PERF-STATIC-20 — separate name collisions from structural evidence

The pinned Cargo-perf async rule matches a method/function name suffix
without resolving the module or receiver type. Its `bind`, `status` and
`spawn` errors are not proof of blocking work. Preserve every raw diagnostic
and its original severity in tor.stdout and summary.json.

The same source snapshot now provides exact AST receiver and constructor
ranges. Only a chain of bind calls rooted directly at an explicitly
qualified sqlx::query/query_as/query_scalar is labeled sqlx_builder_bind.
No import resolution, heuristic line-wide text match or suppression of
the method name. Another receiver, awaited result, alias, unsupported
syntax or missing match remains unresolved_async. Corroborated explicit
std calls remain explicit_std_candidate; non-async rules remain
other_candidate. Explicit test scope is a separate label. These are
review priorities, not proof of runtime behavior or absence of defects.

precision-findings.json retains one record per raw index; the unchanged
raw artifact remains authoritative for full diagnostics and suggestions.
precision-summary.json reports the full accounting, categories and
method breakdown. The same pinned raw analyzer and AST scan must classify
the checked-in positive/negative control at exact lines. No new required
check, automatic code fix, blanket exclusion, or changed PR delta policy.
