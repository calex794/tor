# FLOW-QUALITY-07 — final research acceptance and operational gate

## Scope and decision

The original FLOW-QUALITY work closes arithmetic, coverage and selected mutation-evidence gaps. Research acceptance and operational anomaly-detector acceptance are separate gates. The current change signal is a **descriptive recorded-count change**, not proof of causal loss of readers, nor a calibrated anomaly. The quality status is separate. Unknown observations must not open or close a change episode. No runtime policy, thresholds, scheduling, external-provider settings, migrations or deployment are changed by this package.

**Operational decision: NOT APPROVED.** No representative labeled aggregate operational dataset has been examined in this research series, and none of the 135 exploratory policy slots satisfied the three targets on every synthetic profile. The absence of a suitable universal candidate is a legitimate negative result, not a reason to lower the targets after seeing the results. Do not select, activate or claim validation of a new detector from these experiments.

## Verified evidence at authoring

| Gate | Exact evidence | Status |
| --- | --- | --- |
| Reading and exposure independent PostgreSQL oracles | #1844, #1846, #1850 | Accepted on main |
| HTML materialization, hourly aggregation, coverage | #1851, main post-merge run 49332739178 | 25/25 |
| Combined mutation campaign | #1867, head 75553e45924873a541146bfc334c4bb85cf4a899, run 49357663211 | 34/34 killed, 6/6 restored baselines PASS |
| Combined integration | #1867, run 49357663694 | 25/25, merged as 6261a59b40b31256e3e5e7c27ee0446d896b58b6 |
| CAL-01 | #1870, main post-merge run 49350517558 | 25/25 |
| CAL-02 to CAL-05 | #1874/#1876/#1878/#1884, final CAL-05 REC job 151895531769 | All nine nested Rust calibration tests passed; individual integration runs 25/25 |
| CAL-06 | #1889 independent numerical reference; preflight diagnostics corrected in combined candidate | Exact combined Rust test and integration evidence pending |
| CAL-07 operational validation | No labeled representative operational data supplied | BLOCKED, no detector activation |

Mutation scope: reading 10, exposure counts 8, exposure coverage 6, HTML materialization 4, HTML dimensions 2, HTML coverage 4. A 100% mutation score is limited to these 34 selected defects. No guarantee of absence of other defects. Synthetic probability and replay evidence is conditional on the specified models; it is not measured site traffic.

## Combined test acceptance

Use the repository-pinned Rust toolchain and the normal isolated PostgreSQL integration environment. The full combined PR requires Repository rules, Integration CI, REC acceptance and any other applicable required checks on its exact head. Re-run the six mutation campaigns if their sources, tests, harness or relevant dependencies change. Verify actual test names, expected raw reference rows, clean mutation baselines and no accidental omissions. Do not equate formatting success or a compiled binary with functional acceptance.

```sh
cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration -- --nocapture
```

The expected calibration test inventory is eleven: two Poisson, two conditional exact, one dependent counts/episodes, two calendar, two missingness, two policy sweep. The real PostgreSQL calendar test must also preserve the distinct UTC epochs during autumn and spring DST. Any failure blocks research integration, including mismatch of fixed-seed reference rows. Post-merge checks must be verified before closing the research implementation.

## Operational evaluation protocol (future authorized aggregate-only run)

1. Freeze a candidate identifier, policy/implementation hash, source and semantic version, scope, coverage requirements, timezone/window definition, cutoff date, labels, splits and acceptance targets before inspecting the final evaluation data. Do not tune on the final evaluation partition. Maintain the existing descriptive rule as a comparator; do not treat it as ground truth.
2. Build independent source evidence. HTML: compare observation ledger and durable receipts against an independently reconciled aggregate ingress counter with matching request definitions, filters, deduplication and closed UTC boundaries. Reading: independently reconcile canonical starts/first completions and eligibility evidence. Exposure: distinguish registered opportunities, rendered cards, confirmed views and clicks; audit observer coverage separately. Search-provider data: preserve provider-native finalized dates and source scope; delayed or incomplete data remain unknown. Evidence copied from the tested rollup is not an independent reference. Document any common failure path that cannot be observed independently.
3. Keep only aggregate rows: source/scope digest, source-native window start/end, expected and confirmed units, measured count or null, independently reconciled count or null, recorded loss/failure flags, observer coverage when applicable, reference evidence version, and candidate decision/episode outcomes. No reader identifiers, raw request paths, tokens or secrets. Store sensitive operational extracts in a separately authorized location, not the public repository. Reject duplicate or overlapping reference units when computing independent-block intervals; if observations remain dependent, report dependence-aware uncertainty instead.
4. Label data-quality incidents, normal seasonal/volatile regimes, confirmed sustained declines and ambiguous periods using the independent evidence and incident records before reading candidate outcomes. Preserve ambiguous labels and all abstentions. A real decline is not a data-loss incident; apparent decline with hidden loss and no independent proof is unidentifiable and cannot be a confirmed behavioral anomaly. Use a chronologically separated tuning set and untouched evaluation blocks; balance onset weekdays and cover low, ordinary and volatile volumes separately. Synthetic fault injection can supplement rare operational incidents but must be labeled synthetic and cannot establish empirical operational performance.
5. In shadow replay (no emitted notifications or policy writes), report for each source and agreed volume/variability stratum: number of complete eligible evaluation blocks; flagged stable blocks; confirmed sustained-decline incidents and detection within seven days; detection delay; active episode openings/recoveries; number of unknown/disabled decisions and fraction evaluable; known-loss false behavioral signals; confidence intervals with stated sampling units. Report false openings per time at risk as well as fraction of stable blocks flagged, without interpreting each overlapping look as an independent trial. An unknown snapshot never proves recovery. Avoid pooling across strata to conceal failures.
6. Apply separately approved business limits. For planning only, retain CAL-06 exploratory targets: stable-block flagged fraction <=5%, confirmed 40% sustained-decline detection by day seven >=80%, evaluable fraction >=90%, zero behavior flags/recoveries from explicitly untrustworthy evidence. For an independent-binomial planning example, zero flagged blocks in 59 independent stable blocks gives a one-sided 95% upper limit below 5%; all 14 independent decline incidents detected gives a one-sided lower limit above 80%. These are optimistic minima for single metrics in one independent stratum, not sufficient sample sizes for overlapping windows, repeated tests, multiple strata or actual site decisions. Use exact or dependence-aware intervals as appropriate and predeclare any multiplicity adjustment. If coverage, representative labels, sample size or interval precision is insufficient, record INSUFFICIENT_EVIDENCE, not PASS.
7. Only a separate, reviewed change may select a candidate, define episode recovery/hysteresis and operational notification budgets, and authorize limited rollout. A failure, ambiguous evidence or unacceptable abstention requires continued shadow study or retaining the descriptive rule. No activation by this documentation, CI or synthetic replay.

## Stop rule

The research package may close after the combined tests and post-merge checks pass with the negative policy-selection result preserved. The operational gate remains open until the independent aggregate evaluation and release review above are actually completed. No endless threshold sweep is a substitute for representative evidence. Document results per source and keep data quality distinct from changes in activity.
