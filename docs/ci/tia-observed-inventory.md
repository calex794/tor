# TIA-02A — observed Rust test inventory (I-07/I-09, S062)

This is the first inventory slice of Test Impact Analysis, independent of
the shadow-selection PR #2147. The old selection/acceptance policy and all
test commands remain untouched. Reuse the current suite/matrix registry
from ci_test_map.py; do not create a second hand-maintained suite inventory.

The read-only tool tools/ci_tia_inventory.py accepts a completed Integration
CI run's metadata, exact attempt job listing and decoded job logs. It
preserves run/head/attempt/job identity, observed checkout SHA (PR head
and synthetic merge differ), owning Cargo package when explicit in the
runner's build path, target source, binary and individual libtest names.
It verifies start/result counts and outcome rows, retaining unresolved
blocks separately. Nested subprocess tests, missing summaries, measured
benchmarks, ambiguous packages, and multiline test output are not guessed.
The same logical key can occur under multiple jobs/binaries; keep each
observation, do not collapse different crates into one name. Scenario
tokens in names are discovery hints, not verified S/F mappings.

## Reproduce an observation without running tests

From an authenticated read-only gh CLI session in a TOR checkout:

    repo=calex794/tor
    run=52833644584
    gh api "repos/$repo/actions/runs/$run" > run.json
    attempt=$(python3 -c 'import json; print(json.load(open("run.json"))["run_attempt"])')
    gh api "repos/$repo/actions/runs/$run/attempts/$attempt/jobs?per_page=100" > jobs.json
    mkdir -p logs
    python3 -c 'import json; print(*[j["id"] for j in json.load(open("jobs.json"))["jobs"]],sep="\n")' |
      while read -r job; do
        gh api "repos/$repo/actions/jobs/$job/logs" > "logs/$job.log" || exit 1
      done
    python3 tools/ci_tia_inventory.py --run run.json --jobs jobs.json \
      --logs logs --output tia-observed.json

For a historical attempt use its own metadata and attempt-specific jobs.
The current 25 jobs fit in one page; if the API listing becomes paginated,
the tool rejects incomplete pagination rather than pretending completeness.
Use a fresh scratch directory; don't commit raw logs, credentials or
generated reports. No production service, new permission or CI job needed.

## Initial independent observation (not a run of the new Python tool)

Run 52833644584, attempt 1 (PR #2144), completed success on 2026-12-30 UTC.
All 25 decoded job logs were read via GitHub connector. Workflow head
561f933644b2e9a121500a2e83eb8b2cda62d043; observed checkout in all 25 logs
dd1704fec9c06c0ac52733b853f568e382089530.

658 standard libtest result summaries report 2,969 passed, zero failed,
1,036 ignored observations. These are counts of emitted results, NOT
unique tests or proved total executions: repeated profiles, nested child
processes, and partially parsed test output exist. Ignored in one job
may pass in another. No denominator for scenario coverage is established.

## Remaining TIA-02 work

- Compare named inventory to exact compiled Cargo target/test discovery
  (including ignored tests and feature profiles); use expected/executed
  reconciliation rather than silently accepting missing tests.
- Inventory non-Rust checks (Python, Node, browser, shell, migration/load,
  S3/restore receipts and fuzz targets); reuse existing validated receipts
  and registry, do not infer execution from filenames.
- Review business scenario/function links against actual assertions
  and scenario registries. Distinguish name hints from reviewed witnesses.
- Add a trusted, SHA-bound automatic collection pipeline after proof of
  parsing/identity; integrate with TIA shadow and measured runner minutes.
  Missing or stale evidence must never authorize skipping tests.

No test removed, no new skip rule, no deploy. This PR adds an offline
observation tool and architecture regressions only. It is not a complete
test inventory, dynamic coverage map, or proof of TIA safety.
