# BINARY-SIZE-03 — release candidate, no deployment

## Evidence

- BINARY-SIZE-01: [PR #2050](https://github.com/calex794/tor/pull/2050),
  [run 51713397823](https://github.com/calex794/tor/actions/runs/51713397823).
- BINARY-SIZE-02: [PR #2051](https://github.com/calex794/tor/pull/2051),
  [run 51717274896](https://github.com/calex794/tor/actions/runs/51717274896),
  all five advisory lanes succeeded. The independent Integration CI was
  blocked by REC13 browser failures (attempts 1 and 2, run 51717274744);
  diagnostics tracked by #2052 and #886. No waiver of required CI.

| Profile | Release MiB | Web MiB | CPU / 1000 GET | Peak process RSS | RPS |
|---|---:|---:|---:|---:|---:|
| Baseline | 96.82 | 86.84 | reference | reference | reference |
| Fat LTO | 59.15 | 52.20 | -7.4% | -9.1% | +1.9% |
| Thin LTO + CGU 1 | 57.57 | 50.59 | -6.2% | -17.7% | +5.2% |
| OPT-2 + Thin LTO + CGU 1 | 55.36 | 49.03 | -7.0% | -17.8% | +4.7% |
| Size-s + Thin LTO + CGU 1 | 40.58 | 35.43 | +26.9% | -28.2% | -9.6% |
| Size-z + Thin LTO + CGU 1 | 38.20 | 33.04 | +56.6% | -29.5% | -20.1% |

Deltas use each candidate's paired baseline on the same runner, not
cross-runner absolute throughput. Synthetic catalog workload only.

## Candidate

Choose opt-level 3, Thin LTO, one codegen unit, strip symbols, panic unwind.
Thin-CGU1 has two independent rounds of supportive evidence and the
second stage has nonoverlapping observed baseline and candidate ranges for
throughput and P95/P99. OPT-2 saves only a further 2.21 MiB of the release
bundle; its observed RPS and latency ranges overlap the baseline.
These ranges are not confidence intervals and do not establish production
performance. Size-s/z lose too much CPU efficiency for tor-web.

## HOLD — acceptance before merge

- Full Integration CI and Repository rules on the exact candidate SHA.
  This test/ draft intentionally selects full acceptance, not quick mode.
- Exact production feature build and runtime startup on Ubuntu 24.04 with
  native PG18 and configured loopback S3 adapters, with SHA/capability witness.
- Verify release-mode representative free/paid reader and import behavior,
  not merely successful debug-mode tests or guest throughput.
- Preserve panic unwinding. Owner decision (2026-12-26): adopt stripped
  production binaries without a separate retained debug-symbol archive.
  Less detailed postmortem backtraces and loss of exact source-line
  reconstruction are accepted. No symbol-storage or delivery work is required.
- Resolve or explain existing REC13 CI instability; no skipped mandatory
  tests or merging a red candidate.
- No changes to features, dependencies, Cargo.lock, signing, release delivery,
  deployment configuration, database schema, or VPS. Do not deploy from
  this branch. Candidate remains a draft pending acceptance.

## Extended acceptance

First candidate CI 51725362886: 25/25 SUCCESS, exact full-feature release
startup succeeded. The release-specific workflow now checks optimized
FREE/PAID/import tests on separate disposable PG18 + MinIO runners,
with the existing real scheduled-process restart and import-process
witnesses. The paid lane retains natural expiry timing and WebCrypto.
Cargo test can unify dev features; these runs certify release-profile
behavior, not byte equality with the separately built release bundle.

The fourth lane tests an alternative same-link symbol policy, on a
separate experimental build with line tables and no link-time stripping.
Extract a debug sidecar, strip the runtime and attach the debug link.
Check the full-feature/SHA witness, ELF build IDs, DWARF line section,
debug-link filename/CRC and SHA-256 checksums. Only numeric/hash receipts
are uploaded. No executables or debug files are uploaded, and this policy
is not integrated into delivery. This is diagnostic evidence only; the
owner has explicitly declined production symbol retention. Keep the
candidate on HOLD until exact current-base mandatory CI is green.

The first extended run (51729535994) passed FREE and symbols; PAID lacked
its private screenshot directory and import selected a FREE-only test under
all four features (zero tests). Import now retains FND00's actual FREE-only
process/browser test, installs Chromium, and independently requires the
real full-feature release worker PACK recovery test, before the original
all-feature executable SHA/capability witness. PAID screenshots stay in
the private temporary workspace and are not uploaded. No acceptance gate
is waived; these corrections require fresh CI. HOLD remains.

## Final acceptance status and owner decision (2026-12-26)

- Run 51827640219 passed all four release lanes; run 51827640481 passed
  all 25 integration jobs on the previous candidate. The same-link symbol
  experiment measured 53,435,464 runtime bytes and 190,749,016 debug bytes.
- After HOME-FEED synchronization, run 51835802345 again passed all four
  release lanes. Integration run 51835802328 passed 23/25 but failed the
  concurrent keyed HTML-health registration test in the foundation job.
- The 75 ms production lock timeout and registration idempotency contract
  remain unchanged. The concurrent test requires an initial successful
  registration, exactly one live epoch plus its gap, and exact receipt
  equality; at most one Unavailable contender is retried after both
  concurrent calls finish. Two initial failures or any unexpected error
  still fail the test. Explicit held-lock denial and recovery checks remain.
- No separate symbol store, public debug artifact, VPS storage, or release
  delivery change. The prior storage proposal is declined. Keep the existing
  isolated symbol experiment as evidence; do not make a new storage system
  a condition of acceptance. Exact final stacked-base CI is still required.
