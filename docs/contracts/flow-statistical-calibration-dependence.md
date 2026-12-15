# FLOW-QUALITY-06C — dependent observations and repeated episode checks

Offline stress test of the existing FLOW change evaluator and episode transition. Depends on CAL-02. No production thresholds or scheduling changes.

## Experimental design

Six stationary hourly count scenarios: expected daily counts 50 and 200, each with (1) constant Poisson intensity, (2) independent hourly latent intensity multiplied by .25 or 1.75 with equal probability, (3) the same two multipliers with a .1 probability of switching each hour (stationary initial distribution, lag-one multiplier correlation .8). Counts are Poisson conditional on the latent state. The mixtures are overdispersed and the third model has serial dependence. No permanent shift is injected; temporary intensity differences are real, so mixture alerts are not necessarily false claims about short-term demand. They measure stationary-regime alert burden, not false discovery of all forms of change.

Each scenario contains 512 fixed-seed pseudorandom paths, 48 warmup hours and 672 monitored hours (28 days), with adjacent rolling 24-hour windows. Compare 672 hourly looks with 28 daily looks on the same path. Exactly 2,150,400 decision/transition evaluations across the two cadences, with 2,064,384 actual hourly evaluations and daily reuse. All sources are complete and known loss is zero; CAL-05 will vary quality. The existing reading minimum is 50 for the first group and HTML minimum 100 for the second. Candidate C and D flags retain the effect/minimum gates from CAL-02 and are counted separately, without inventing candidate episode transition semantics. Existing episodes use real evaluate/transition, including Unknown persistence and 24-hour opening cooldown.

## Independent deterministic reference results

| Daily mean | Model | Hourly active | Hourly C | Paths with emitted opening | Openings per path | Daily paths with emitted opening |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 50 | Poisson | 3.76% | 0.73% | 511/512 | 4.74 | 332/512 |
| 50 | Independent mixture | 10.68% | 4.91% | 512/512 | 8.76 | 499/512 |
| 50 | Persistent mixture | 22.00% | 18.42% | 512/512 | 9.00 | 512/512 |
| 200 | Poisson | 0.017% | 0.017% | 26/512 | 0.053 | 2/512 |
| 200 | Independent mixture | 7.22% | 7.22% | 512/512 | 7.37 | 467/512 |
| 200 | Persistent mixture | 27.82% | 27.82% | 512/512 | 11.00 | 512/512 |

Reference generated independently using the specified xorshift32 generator, inverse hourly Poisson CDF, direct integer decision rule, conditional binomial cutoff table and separate episode state model. The checked-in Rust replay asserts all raw counts against that reference; CI pending. Random simulation is not an exhaustive probability proof, and hours within a path are not independent trials. Results are not site forecasts.

Main implication: nominal per-window alpha under a homogeneous Poisson assumption does not ensure a stable monthly notification burden. At expected 200, candidate C's significance gate often adds nothing to the 30% observed effect gate even under substantial overdispersion. The existing cooldown reduces openings but does not reduce active checks and can suppress a recovery notification for an unannounced opening. Before policy selection, test matched calendar windows, correlated null models, episode-level criteria, injected sustained drops, and unknown/loss behavior. Do not equate no flag with evidence of recovery.

Run: cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration -- --nocapture.
