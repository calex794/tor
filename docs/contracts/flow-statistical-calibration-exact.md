# FLOW-QUALITY-06B — exact conditional count comparisons

Offline statistical calibration only. Depends on CAL-01 (#1870). The policy in production is unchanged. For independent Poisson event counts X (current) and Y (previous) with equal exposure duration, conditional on N=X+Y the count X is binomial with p=r/(1+r), where r is the hypothesized rate ratio. See R stats poisson.test (https://stat.ethz.ch/R-manual/R-devel/library/stats/html/poisson.test.html) and Fay 2010 (https://journal.r-project.org/articles/RJ-2010-008/). The one-sided lower-tail test rejects r>=r0 when P(X<=x | N,p0)<=alpha. Inverting the same tail gives a one-sided upper confidence limit for r. Exact refers to the discrete distribution, subject to numerical precision and model assumptions.

## Candidate gates

All candidates retain complete evidence and the existing observed-count and effect-size gates. A: current rule only. B: also reject no decrease (r0=1), alpha=.05. C: same, alpha=.01. D: reject r>=.7, alpha=.05; a stronger claim that the true drop exceeds 30%. Lack of a flag is not proof of health. Alpha values are exploratory, not approved production targets. Rates below are unconditional over complete synthetic windows, including small-baseline abstentions.

| Expected prior | Minimum | True ratio | A | B | C | D |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 50 | 50 | 1 | 3.8327% | 3.5948% | 0.7754% | 0.0246% |
| 50 | 50 | .7 | 37.3822% | 35.4032% | 19.1305% | 3.7607% |
| 50 | 50 | .5 | 51.4038% | 51.1098% | 46.7963% | 28.4869% |
| 200 | 100 | .7 | 50.2588% | 50.2588% | 50.2588% | 4.4638% |
| 200 | 100 | .5 | 99.7680% | 99.7680% | 99.7680% | 86.5321% |

A model check gives p=.064198 for 35 versus 50, with 95% upper rate ratio 1.02733. For 140 versus 200, p=.0006705 but the upper ratio is .84361; there is evidence of a decrease, not enough to assert that the true decrease exceeds 30%. At 100 versus 200 the upper ratio is .61516. A zero previous count has no finite upper rate-ratio limit in this reference.

The test evaluates all 56 CAL-01 scenarios for four policies (224 policy/scenario combinations). It uses direct probability recursion, no external crate or random data. A single conditional alpha does not control repeated overlapping tests, multiple rules or an episode false-alert budget. Unknown coverage is not repaired by a significance test. Counts across readers, chapters and hours can be correlated or overdispersed; model misspecification invalidates nominal alpha guarantees. CAL-03 must assess these issues before choosing a rule or label.

Run: cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration -- --nocapture. Exact-head and integration CI are pending at authoring.
