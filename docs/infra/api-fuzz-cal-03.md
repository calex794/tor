# FUZZ-CAL-03 — deeper mutation calibration

Stacked on FUZZ-CAL-02 at fcce262a3f97e587c84ed78b0de6ca1a569cd199. Preserve the original
12 mutations and add 13 non-identical curated production-source mutations
in catalogue v2, for 25 total. Every mutation anchor is verified to be
unique in the corresponding real production file and belongs to the
target's declared passport scope.

The additional catalogue stresses three distinct limitations:
- shared oracle constants and predicates (guest prefix and filename);
- semantic holes despite executed lines (final-block completion,
  title boundary, sidecar authority);
- production limits beyond raw or structured smoke generation
  (UTF-16, ZIP/DOCX entry count, crypto plaintext, encrypted PACK count).

TTL, append equality and administrative hold provide additional positive
calibration controls. These categories are hypotheses, not observed
survivors or actual product bugs. Do not repair any target before the
extended baseline experiment has measured it.

Reuse the same isolated workflow and exact smoke configuration. A
manual run can select either catalogue or both; PRs exercise both and
build the original binary once per target. Per-catalogue results and
catalogue content hashes are included in evidence. No new fuzz engine,
production source, production dependency, secrets, deployment or
network service. This branch is separate from the running FUZZ-CAL-02
campaign and must not cancel or alter its evidence.
