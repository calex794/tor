# FLOW-QUALITY-06F — exploratory policy selection

Offline only. No candidate selected for deployment. Depends on CAL-05; all inputs are complete synthetic observations. Prior CAL-05 proof gates remain mandatory; this sweep does not impute observations or repair silent loss.

## Prespecified exploratory acceptance gates

For each of four profiles separately: at most 5% of stable-regime trajectories with a flag during 28 monitored days; at least 80% of trajectories with sustained 40% decline flagged by day 7; at least 90% evaluable daily looks over 28 days in both cases. These are engineering targets for this experiment, not approved business policy or inferential error guarantees. A 50% decline is an additional stress control. A flag is not an emitted notification or an episode, and a stable regime can contain real transient declines.

## Two exploratory grids

Profiles: weekday/weekend expected counts 240/120 or 100/50 with independent Poisson daily counts; and 240/120 with latent daily multipliers 0.8/1.2 (switch probability .25) or 0.6/1.4 (switch probability .2), stationary symmetric starting state. Sustained effects 0%, -40%, -50%; 448 trajectories per profile/effect/seed, equally distributed over all seven onset weekdays. Compare policies on identical samples within each trajectory. History adapts after an injected decline. All evaluation looks are daily; unknown or nonqualifying observations reset consecutive-flag streak. No new episode closure rule.

First grid: 54 slots, adjacent, Lag7 and Pool4 daily baselines; observed declines of 20/30/40%; minimum baseline 50/100 events per day; persistence 1/2/3 consecutive looks. 28-34 warmup days. Independent tuning and replication seeds 0x243f6a88 and 0x13198a2e.

Second grid: 81 slots, 1/3/7-day rolling current blocks versus four disjoint prior weekday-matched blocks; 20/30/40%; minimum 20/50/100 per baseline day; persistence 1/2/3. 35-41 warmup days. Independent tuning and replication seeds 0xa4093822 and 0x299f31d0. This second exploratory search was designed after observing first-grid failures; it is not a previously frozen final holdout. The seeds are independent replicates of synthetic models, not representative production validation.

Both grids: 40,642,560 policy comparisons total, 21,504 paths generated across the two grids and two seeds. Exact integer thresholds, no rounding pooled mean. Path count = 4 grids/splits x 4 profiles x 3 effects x 448 paths = 21,504. All 54 and all 81 tuning slots fail at least one prespecified criterion across the full profile matrix. The checked-in test compares independent raw replay reference rows and checks no tuning candidate qualifies.

## Selected fixed comparison rows from independent replication

| Policy | Profile | Stable flagged paths / 448 | 40% drop flagged by day 7 / 448 |
| --- | --- | ---: | ---: |
| Adjacent 30%, min 100, 1 day | high Poisson | 448 | 447 |
| Pool4 daily 30%, min 50, 2 days | high Poisson | 0 | 448 |
| Pool4 daily 30%, min 50, 2 days | moderate mixture | 127 | 401 |
| Pool4 daily 30%, min 50, 2 days | strong mixture | 433 | 365 |
| Pool4 7-day 30%, min 20, 1 look | high Poisson | 0 | 448 |
| Pool4 7-day 30%, min 20, 1 look | low Poisson | 0 | 448 |
| Pool4 7-day 30%, min 20, 1 look | moderate mixture | 11 | 386 |
| Pool4 7-day 30%, min 20, 1 look | strong mixture | 355 | 345 |
| Pool4 7-day 40%, min 20, 3 looks | strong mixture | 138 | 156 |

The last candidate has only 1/448 first-week detections in the high Poisson scenario. Smoothing alone is not a universal fix. In the first grid the current descriptive rule is the adjacent 30%/100/one-look reference evaluated daily, not the live hourly schedule. It has only 146/448 first-week detections in the low-count decline scenario. No candidate is selected by rank or by retuning on replication data.

## Decision and next gate

Keep the existing recorded-change rule descriptive; do not describe it as a calibrated anomaly detector. Preserve coverage proof and Unknown semantics. Investigate variance-adaptive, source-specific predictive limits, persistence measured in fresh non-overlapping evidence, and separate short-term descriptive versus sustained-change signals. Before any activation, establish a representative aggregate reference and a held-out episode-level false-alert/detection-delay budget; use separate real operational acceptance. No claim that these deliberately stressful scenarios represent pandaolate.ru. CAL-07 should close the research package with explicit limits and an operational validation contract, not pretend the synthetic search passed.

Run: cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration::selection -- --nocapture. Exact-head and integration CI pending.
