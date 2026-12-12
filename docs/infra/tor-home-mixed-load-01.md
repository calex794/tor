# HOME-PERF-07 — exact mixed homepage baseline

Diagnostic only, do not merge. Base 8114b2f1 contains HOME-02/03/04
and A4. R3 and batching not included. Reuse existing HTTP runner,
release binary and disposable PG18 dense100k seed. One new branch-gated
step, 45-minute diagnostic job cap; no second workflow. Existing
pool=3, mixed selection 250ms deadline, outer 400ms budget unchanged.
Only numeric SQLx telemetry added to exact isolated branch; no production
behavior or output change. No cache or additional storage dependency.

Seed 100k books, 10000 active assignments / 3000 distinct books, 500
synthetic member sessions, two different hidden books per reader,
40 held books and 30k synthetic canonical first-release facts.
No observation events or purchased/age-elevated accounts. No
browser/assets/CDN/post-render activity. This is baseline HTTP SSR,
not a real traffic estimate. Owner quota is soft and the existing
dense catalogue is largely unowned; keep owner-diversity acceptance
in the real PG suite, not a new ungrounded hard cap in this test.

Four sequential guest/member controls; 25/100/250/500 arrivals/s for
15s and 1000 arrivals in 1s, not 1000 exactly simultaneous connections.
Every 200 must render the exact 12 release IDs in current canonical
order. Within the top mixed strip: 40 distinct eligible cards,
<=10 editorial and >=30 organic, no hidden book, no misclassified
active campaign, exact winning campaign receipt. Static compact SQL
oracle independently exports eligible basic IDs and winner ID before
traffic; compare to each rendered article. Zero ACL/receipt/release
errors and complete numeric SQLx evidence required. Correct incomplete
responses, timeouts, drops and latency all retained; high-load failure
is a capacity observation, not a successful load target. Require
control success. No production config changes. Future R3 A/B must
reuse this exact fixture and policy; first prove 100 complete pages/s.

Record complete-response counter rate and completeness over attempts plus
k6 dropped iterations. Assert all eligible fixture IDs fit the compact
oracle, exactly 40 held books, explicit release aggregate ordering.

## Fixture correction after run 49026928170

No mixed HTTP stages executed: seed assertion failed with one aggregate
error, artifact 16640072996. The previous oracle assumed every eligible
book ID was within 1..100000 even though preceding purchase smoke tests
create additional legitimate books. This is a plausible fixture issue;
the original error did not identify which predicate failed.
Retain exact dense seed count (source identities), hold/campaign/reader/
preference/release counts, print individual measured counts, and validate
before committing. Bound eligible catalogue cardinality to 99000..101000,
not ID magnitude. Export sorted exact eligible (ID,winner) pairs for the
whole fixture and binary-search them in k6 SharedArray; unknown IDs still
fail, including held books, and exact receipt and membership checks remain.
No weakening of response completeness or authority. Keep the 100k dense
catalogue and existing earlier smoke tests. Also record seed output and
errors in the artifact. A second independent failure in foundation is
the existing global opening-slot fixture (#1816), not evidence of a
mixed-home regression; this diagnostic branch does not alter that test.

## Paired release-query comparison

Completed baseline run 49033526722 on b2b6db37:
control 2/4 complete, p95 408ms. At 25/100/250/500 arrivals/s,
0/276, 0/475, 0/1063, 0/2138 complete; burst 0/560. At 25,
100 arrivals dropped and all 276 HTTP attempts lacked the top strip.
At 100, 1026 dropped, 140 HTTP/cache errors. Successful-response
median cumulative acquire time 1642.869/6100.938ms respectively.
No detected ACL, duplicate, receipt or release order mismatch; not
a passing capacity gate. Full integration failed only at the shared
opening-slot fixture. That independent repair #1816 passed 25/25
and is now merged at bb892d8c.

Use accepted main bb892d8c plus the exact R3 candidate migration and
SQL from #1810 376afbce. The only diagnostic SQL switch is gated to
the existing isolated branch/DB; both variants use the same release
binary, projection-installed DB, same fixture and oracle, unchanged
HOME allocator, pool=3, permissions, cache-control and deadlines.
Two rounds reversed R0/R3 then R3/R0; per-arm 4 sequential controls
and 5,25,100 arrivals/s for 15s (16 measured stages). Low-rate arm
helps identify saturation even below 25. Preserve old higher-rate
baseline artifact; focus next on the actual service target, not
repeat failed 250/500 bursts. R3 controls must pass; R0 failures
remain evidence, not discarded. Same zero authority/release/telemetry
error gate. Record exact source/projection parity and total bytes
of projection and indexes. This does not isolate write amplification,
which needs a separate paired write experiment. No production change
or migration execution outside disposable CI; never merge this PR.
