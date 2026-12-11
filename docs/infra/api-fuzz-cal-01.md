# FUZZ-CAL-01 — existing-oracle mutation calibration

Reviewed against 387f731e12c65e08ea1115e0ab32c064cf93a7a5. This experiment covers all ten existing
libFuzzer targets with ten curated one-site faults and two separate
production-size boundary challenges. It does not estimate the percentage
of bugs in TOR or serve as a general mutation-testing score.

The dedicated workflow uses the same pinned toolchain, ASan, seed,
starter-corpus generator and per-target smoke budget as the current
passports. Each target must first pass on the unmodified checkout. A
single mutation is applied only inside a disposable runner, compiled and
tested against a fresh copy of the original synthetic seeds. The runner
restores the original bytes in a finally block and checks git cleanliness.
No mutated sources or binaries are uploaded, no network services are
exercised, no cache is published, and no deployment is performed.

A killed mutant requires an actual libFuzzer assertion crash, a saved
counterexample, matching mutant replay and successful original replay.
A successful bounded campaign on the mutant is a survivor. Build failure,
timeout, missing artifact, unexpected exit, identical binary, baseline
failure or failed replay is inconclusive, never a kill. Initial-seed
detections and newly generated counterexamples are reported separately.
The two exact-size boundary challenges intentionally exceed the smoke
input cap; they are separately reported to distinguish an exploration
limit from weak assertions. No mutant is ever committed to production
source. Only the test harness and its mutation catalogue are committed.

Next: inspect actual logs and counterexamples, improve surviving oracles
or generators, run a second calibration, then conduct longer campaigns
with distinct seeds. A mutation kill is synthetic calibration evidence,
not a real production defect.

## First observed campaign and FUZZ-CAL-02

Run 48859158614, head 47570b135a91ef28cd0d5e0975d4aae38425f176:
all three calibration jobs passed, ten standard mutants killed, two
boundary mutants survived, zero inconclusive. Seven counterexamples were
classified as initial inputs and three as newly generated (guest-percent,
refund-precedence, import-empty). All ten mutant replays failed as
expected and the original replays succeeded. These are selected synthetic
faults, not an overall security score. Existing deterministic release
controls in quality_import.rs already exercise the two size limits; the
observed gap is in the coverage-guided smoke campaign itself.

Add six compact FZB: seeds and a structured boundary generator to the
existing import_text target. Exercise exact character and byte thresholds
with real nonblank bodies, preserve the 16 KiB raw input cap and use fixed
independent threshold numbers. Corpus schema v2 intentionally invalidates
old cache identity. Register the dedicated calibration workflow in the
strict workflow inventory rather than disabling the architecture check.
Repeat the unchanged mutation catalogue; no result for the strengthened
campaign is claimed before fresh CI. No production source changes.
