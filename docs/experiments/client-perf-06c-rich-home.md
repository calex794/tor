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
