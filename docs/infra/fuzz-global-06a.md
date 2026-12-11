# GLOBAL-06A: exact-checkout evidence join

Collect successful artifacts from the same merged checkout SHA. The offline
join is deliberately independent of CI execution and never treats artifacts
from different commits as comparable, even if some source files happen to
match. Keep ordinary tests, eight runtime profiles, the registered libFuzzer
targets, two Chromium profiles and SQL/infrastructure evidence separate.

Run from a clean checkout of the recorded SHA. Extract successful workflow
artifacts into separate directories; pass each of the ten raw Rust evidence
JSON files with repeated --test-report, the original successful fuzz
coverage-report directory (not its minimized subdirectory), and the two
browser report.json files and SQL report.json, for example:

    python3 tools/global_coverage_join.py \
      --test-report evidence/default.json --test-report evidence/s3.json \
      --test-report evidence/postgres-foundation.json \
      --test-report evidence/postgres-reading.json \
      --test-report evidence/postgres-commerce.json \
      --test-report evidence/minio-storage.json \
      --test-report evidence/minio-cover.json \
      --test-report evidence/minio-paid.json \
      --test-report evidence/minio-free.json \
      --test-report evidence/minio-import.json \
      --fuzz-report evidence/fuzz \
      --browser-visual evidence/visual/report.json \
      --browser-reader evidence/reader-browser/report.json \
      --sql-report evidence/sql-infra/report.json \
      --output evidence/combined.json

Missing profiles fail by default. Explicit --allow-partial reports every
missing profile; a missing measurement never becomes zero coverage. A
complete-input result is not proof of complete application coverage. Rust
combines executable and executed line identities; reports additionally
distinguish new fuzz hits on already test-mapped lines from additional
executable lines. Per-profile function/region/branch counts are never summed
across builds. The gap queue preserves unmapped files, empty mappings,
uncovered line counts and review hints for test-named sources.

Browser union validates tracked source SHA-256, UTF-16 offsets, canonical
ranges and reported counts. SQL validates tracked blob identities, both
application lanes and explicit syntax/unmeasured states. No aggregate
percentage across languages. Production-only Rust classification, ignored
test classification, SQL routine/trigger coverage and runtime infrastructure
tests remain separate work. Offline validation does not authenticate GitHub
job success: retain and verify successful run provenance before supplying
artifacts.

The existing fuzz workflow gets three additional PR-only path filters to
produce compatible evidence for this package, using the same single engine.
Normal push triggers, campaigns and release gates are unchanged.
