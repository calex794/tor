# FLOW-QUALITY-06E — missing evidence and hidden loss

Offline tests only. Depends on CAL-04. No new runtime policy, imputation, database changes or deployment. The existing production change evaluator is checked separately from candidate Pool4 arithmetic.

## Coupled reference model

4,096 fixed-seed draws. Four independently complete historical counts with Poisson mean 200 each. Current stable count is the sum of independent retained and missed components (means 120 and 80). A true 40% intensity drop is coupled to the retained count; a stable process with independent unobserved 40% thinning records exactly the same retained count. Neither the effect threshold nor a significance test can distinguish these two cases from identical recorded evidence alone. This is a deliberately idealized identifiability control, not an estimate of silent loss in production.

Nine paired scenarios, three candidate policies, 110,592 comparisons. Strict Pool4 requires complete proof for the current period and all four historical periods. Zero-fill intentionally substitutes absent counts with zero, retains four historical denominators and ignores proof. Available-case intentionally drops missing historical values, adjusts the denominator and ignores proof for numeric current counts. The latter two are unsafe comparison controls, not proposed production modes. A no-flag result is not proof of recovery.

| Scenario | Strict active / unknown | Zero-fill active / unknown | Available-case active / unknown |
| --- | ---: | ---: | ---: |
| Clean stable | 0 / 0 | 0 / 0 | 0 / 0 |
| Genuine 40% drop | 3876 / 0 | 3876 / 0 | 3876 / 0 |
| Hidden loss, same retained count | 3876 / 0 | 3876 / 0 | 3876 / 0 |
| Marked current loss | 0 / 4096 | 3876 / 0 | 3876 / 0 |
| Incomplete current coverage | 0 / 4096 | 3876 / 0 | 3876 / 0 |
| Absent current measurement | 0 / 4096 | 4096 / 0 | 0 / 4096 |
| Missing highest historical count during true drop | 0 / 4096 | 237 / 0 | 3733 / 0 |
| Missing lowest historical count during true drop | 0 / 4096 | 533 / 0 | 3983 / 0 |
| All historical counts absent | 0 / 4096 | 0 / 4096 | 0 / 4096 |

All other outcomes in each row are no flag. History selection by largest/smallest count is an intentional extreme missing-not-at-random stress case; it is not a claim about actual missingness. Strict abstention preserves semantics, but loses detection availability when proof is incomplete. Independent operational collection evidence is required to reduce this tradeoff. Do not repair silent loss by trusting a numeric baseline, changing a p-value, or interpreting no flag as a healthy service.

## Production quality contract regression

All six real change rules receive seven invalid-evidence variants (current/previous coverage, recorded loss, failure, missing count in either period, unavailable source), plus six card observer-specific variants. Each must return its exact Unknown reason, create no episode from empty state and preserve an already open episode without recovery. The control is a verified zero against 200 previous events, which must remain a genuine active drop. This adds 48 quality/episode cases. No candidate episode semantics are inferred.

Reference totals computed independently from the Rust replay using xorshift32 inverse Poisson CDF; exact-head CI remains pending. Model uses only synthetic aggregate counts. No production loss frequency, provider coverage or operational readiness is established. Run: cargo test --locked -p tor-recommendations --lib flow_signals::tests::calibration -- --nocapture.
