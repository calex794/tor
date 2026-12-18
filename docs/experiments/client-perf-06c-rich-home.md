# CLIENT-PERF-06C: joint real rich personalized HOME

The previous independent REC and WebP measurements do not measure their combined cost.
Use the established disposable PostgreSQL + MinIO cover lane after the existing
owner and account tests. Restart the real server with the native REC flags.
Seed 1,000 public catalogue books with accountable owner/member and published
free chapters; register two independent readers and persist real reader progress.
Select cover upload targets from their actual native HOME cards (all available
fixture recommendation links and 16 other cards per reader). Generate distinct
480x720 synthetic PNGs, upload using the ordinary owner form, run the real cover
worker and perform actual two-step approval as a different moderator. Require
distinct public RIFF/WebP response digests and deny publication before approval.

Measure the same personalized HOME with desktop and mobile viewports, both themes,
before forced scrolling and after real lazy-image decode. Each decoded case must
show at least 16 verified distinct approved images, including at least five native
recommendation books. Record actual counts, decoded pixels, resource bytes,
CDP JS heap/DOM/network and diagnostic post-GC values. Results are not whole-process
PSS, cold-cache measurements or production percentiles. Source images are
synthetic; only selected inventory books have covers, not all 1,000. No request
interception, production changes, threshold calibration or deployment.
The additional workload is bounded to 64 processed covers; require CI evidence
before claiming acceptance.

## First real CI attempt

Run 49956305747: 23/25 jobs passed. The pre-existing four H-web-11 owner cover cases and account checks passed; the new workload failed before catalogue insertion because PostgreSQL interpreted `'+n'` as numeric addition. Correct to text concatenation `||n`, keep all acceptance requirements, and re-run on the updated main. No joint rich HOME measurements yet.

## Second real CI attempt and corrected scenario

Run 50054951458 (23/25) uploaded and approved at least 24 distinct real WebP covers, but failed the combined page coverage assertion. Source review of `recommendation_http/decorate.rs` and `recommendation_http/pages.rs::panel_observed` confirms that the native HOME recommendation panel is text-only; it deliberately does not render cover images. The former requirement of five covered REC cards was incompatible with the product. It is not a storage or decoding failure. Replace that requirement with at least five native REC links and at least sixteen distinct verified decoded ordinary shelf covers on the same authenticated page, all four viewport/theme cases. Keep real processing, moderation, 1,000 books, independent reading histories, distinct digests, and ordinary lazy loading. Prepare at least 24 actual ordinary card identities per reader with up to three refresh rounds and the existing 64-upload cap to tolerate changes in shelf composition. Report actual coverage counts before assertions. No production markup changes and no simulated image responses.

## Third attempt: separate normal loading and decoded stress

Run 50070288242 confirmed 27 distinct approved WebP covers, 60 ordinary cards and ten recommendations per actor, and 24 covered ordinary identities per actor before final navigation. It stopped at the per-image native lazy-load wait (15 seconds); the available evidence does not establish whether horizontal clipping, lazy scheduling or another cause prevented the image from loading. The ordinary initial measurements remain untouched. Scroll the actual document naturally and record how many selected approved images decode, then explicitly switch only remaining approved document images to eager for a separately labelled controlled-decode stress measurement. Require all selected document images to decode, at least sixteen distinct ordinary covers and five native recommendation links in each viewport/theme case. No substitute image URLs, mock responses, hidden HTTP errors or production loading changes. Capture image states and actual response/failure diagnostics on timeout. Report natural and eager-requested counts so controlled stress is never mistaken for natural lazy-load behavior.

## Repeat acceptance on FLOW-SESSION #1955

On exact head 4790ddfd, author-cover job 155277257328 prepared 24 approved
ordinary covers but recorded 21 natural decodes and three complete images
with zero natural dimensions. Its listeners were attached after navigation,
so the initial HTTP status/failure evidence was missing. Retry job
155303945499 decoded all 24 on both desktop themes, then failed the
mobile preparation coverage assertion before measuring decode; the prior
two-actor selection had reported 24 approved identities per actor.
Do not infer a storage or FLOW regression solely from these two failures.

Keep the actual 1,000-book personalized HOME, real owner upload/worker/
moderation, global 64-distinct-cover cap, all four viewport/theme cases,
at least 16 approved ordinary document covers and five native REC links,
and exact decode/HTTP/transport assertions. Before each measured case,
verify the approved ordinary book identities in the actual new document.
If fewer than 16 are prepared, top up to 24 via the real pipeline, with
at most two additional preparation rounds per case within the existing
global cap. Never retry a measured image failure or choose a measurement
based on image results or timing. Owner/reviewer pages remain closed
during snapshots. Use a fresh page per case in the same authenticated
context, with network listeners installed before navigation; log the
approved-identity versus rendered-tag distinction and initial request
failures. No production cover or FLOW code change, no altered decode
timeout or acceptance threshold. Re-run all mandatory gates.

## S025 / H-02 — bounded card admission

On 6b0dd79b, job 155372940736 selected 24 approved ordinary cards.
The desktop light page received 19 HTTP 200 and five HTTP 503 responses.
All five failures were actual responses with zero decoded dimensions.
The response code alone cannot distinguish the admission, database,
integrity or storage error paths. A seventh overlapping request at the
existing six-permit gate is independently sufficient to produce a 503.

Keep six active reads, the object size limit, the storage deadline,
checksum validation and the second publication check. Up to 24 card
requests may wait for a permit for 250 ms before any database or object
read. Main images still fail fast when all permits are occupied. Test
waiting capacity, overload, cancellation, recovery and stalled reads.
After the four unchanged viewport/theme measurements, fetch a separate
wave of 24 distinct approved public card URLs concurrently. Verify every
response against the digest stored for that exact book at approval.
No response retry, substitution or relaxation of the measured page checks.
