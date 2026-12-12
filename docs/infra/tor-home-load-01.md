# TOR-HOME-LOAD-01 — actual editorial homepage capacity

Reuse the existing TOR isolated HTTP load workflow and its 100k-book fixture,
k6 installation, migrated PG18 and optimized tor-web binary. Only branch
i/tor-home-load-01 runs this additional evidence step. No production changes,
new workflow or runtime pool settings. Current main is the control; run the
same profile with accepted A4 later for a comparable before/after. The test
keeps the existing 400ms promotion budget. It is an HTTP SSR read profile,
not browser/CDN/asset fetches or post-render impression-event load.

The home promo strip has 10,000 live assignments for 3,000 basic visible
books. Forty books have priority 100; duplicates have lower priority.
500 distinct fixture members each hide a known high-priority book, rotating
which book is hidden across 40 groups. Guests must receive all 40 highest
priority books. Each member must receive the other 39 and one authorized
replacement. Check the actual HTML book IDs, duplicates, no-store and HTTP
status, without depending on the 5-minute rotation order. An HTTP 200
with omitted/incomplete promotion is not successful delivery.

Four unloaded controls; steady 25/100/250/500 arrivals/s for 15s each;
1000 scheduled arrivals over 1s as a burst. In the burst, intended mix
is 500 guests and 500 distinct member sessions, with dropped iterations
reported. No claim that all arrivals started concurrently. Preserve every
failed stage and actual delivery/latency/generator evidence. A missing stage
or authorization violation fails the experiment, while latency, dropped
arrivals and missing promotions at higher load remain capacity evidence.
Compare only same-profile results; runner noise and existing fixture
state must be considered. Current fixture has sparse release activity and
no real S3 or browser-side exposure traffic, so it cannot establish full
production capacity. Do not merge this diagnostic-only branch.

SQL fixture sessions are disposable deterministic test identities, not
credentials for real accounts. Loopback-only DB, role, branch and CI
guards are mandatory. No runtime timeouts, admission, financial operations
or access checks are altered.
