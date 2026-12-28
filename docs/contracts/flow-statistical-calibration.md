# FLOW-QUALITY-06A — statistical calibration of existing change signals

Status: offline baseline reference, not production statistical acceptance. The rule is a descriptive recorded-drop flag, not a calibrated hypothesis test or a causal diagnosis. No runtime policy changes.

## 1. Existing contract

Six change signals (HTML, reading starts/completions, Google/Yandex clicks, card views) compare adjacent equal complete windows. The previous observed count must be at least 50 for canonical reading or 100 otherwise; current <= 70% of previous is active. Missing evidence, known discards, failures and inadequate card observer coverage remain separate abstention gates. Reading completion is a first retained chapter completion per account/book, not whole-book completion.

## 2. First independent reference

For complete observations, assume independent Poisson previous and current counts with means lambda and r*lambda. Integrate the exact discrete probability mass (0..600, verify total mass within 1e-10 for all chosen means). The reference uses integer cutoff floor(7*previous/10). The actual production evaluator is checked exhaustively for all six change rules on a 601 x 601 count grid (2,167,206 evaluations), with separate known-loss and partial-coverage controls. The 56 scenario rows cover seven expected previous means, four true ratios and two minimum policies. No random seed, network, DB or new dependency.

Metrics: P(active), P(unknown) and P(healthy) over ALL windows; report conditional alert rate among evaluable windows separately, never discard abstentions. A null ratio of 1 tests false alerts; ratio 0.8 tests flags below the contractual effect size; 0.7 and 0.5 test detection at and beyond the boundary.

Indicative analytical results (not observed production rates):

| Minimum | Expected previous count | True change | Active | Unknown |
| --- | ---: | ---: | ---: | ---: |
| 50 | 50 | 0% | 3.83% | 48.12% |
| 100 | 100 | 0% | 0.64% | 48.67% |
| 100 | 200 | -30% | 50.26% | <0.001% |
| 100 | 200 | -50% | 99.77% | <0.001% |

An observed minimum is not a guaranteed sample size or a significance test. Approximately half of exact-boundary drops remain undetected at high counts under this model. Repeated overlapping windows are correlated; single-window false-alert probability is not the false episode rate. Poisson independence excludes clustered arrivals, weekday seasonality, exposure composition changes and shared account/book effects. It is an optimistic baseline only.

Run: `cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration -- --nocapture`. CI must confirm the new tests. No operational or alert-threshold changes are authorized by this reference.

## 3. Remaining gates

CAL-02: compare count confidence intervals and one-sided exact conditional tests, predeclare effect sizes, false-alert targets and detection power. CAL-03: add overdispersion, correlated hourly arrivals and repeated episode transitions. CAL-04: matched-hour/day calendar controls and DST/source-native date semantics. CAL-05: known and hidden missingness stress tests, explicitly no inferred zero or coverage from data presence. CAL-06: threshold comparison and held-out synthetic evaluation with predeclared targets, then approved policy change only if supported. CAL-07: independent aggregate-only operational validation against representative real evidence; no activation, external providers, personal data or production claims without separate authorization.
