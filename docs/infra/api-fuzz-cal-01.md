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
