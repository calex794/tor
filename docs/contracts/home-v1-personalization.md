# HOME V1: personalised discovery and advertising

Product direction accepted 2026-12-12. Preserve existing ACL, moderation, privacy and financial boundaries. Source: https://app.notion.com/p/43132a84beec814b9d35f00f4b2bafa8. This is a target specification, not a deployment claim.

## Surfaces

* Top shelf: full-width horizontal scroll, up to 40 distinct books. Relevant organic and clearly labelled editorial/paid campaigns, bounded exploration. Paid selling remains disabled until independent financial acceptance.
* Continue reading: only the reader's own canonical progress. No advertising.
* Day top: actual aggregate popularity, explicit exclusions, no advertising weight.
* New releases: recency, moderate relevance and diversity. No advertising.
* Recommended for you: organic relevance. Underexposed books: relevant, sufficient evidence of low exposure, unknown is not zero. Editor's choice: transparent separate editorial attribution, not covert paid promotion.
* Responsive, accessible, usable without JavaScript; preserve page order controls, native horizontal scrolling and current design system.

## Selection

Before truncation, live rights/visibility/age/moderation/session, explicit excludes, deduplication, separate candidate retrieval for relevant and exploratory books. Explicit profile choices, library and private ranking may contribute interests without recording individual advertising history. Genre, tag, fandom weighted separately; unknown preference is not dislike. Existing ranked seeds remain private. Exclude already-reading titles from discovery advertising. Prioritize relevance over campaign weight and pacing; if insufficient relevant advertising, fill with organic. Treat account owners consistently irrespective of platform affiliation. No guarantees of reach. Respect constraints in all fallback paths.

Initial tunable parameters: 40 total, at most 10 promotional cards combined at launch, up to 80 percent personalized with sufficient signal, approximately 20 percent exploration, soft owner cap 30 percent, preferably two other owners between books from the same owner, no adjacent promotion, 5-minute rotation. Keep prior paid/editorial split proposals historical; no paid activation. Version policy and support rollback. Do not silently relax access or explicit exclusions. These parameters need functional and performance acceptance.

## Delivery sequence

- HOME-05A: common existing REC ranked interests; fix stack acceptance (#1759, #1760, #1769, #1780).
- HOME-05B: profile choices and exclusions (genres, tags, fandoms, authors, books).
- HOME-05C: weighted interests, library, fandoms, indexed retrieval.
- HOME-05D: aggregate popularity and confirmed low exposure.
- HOME-05E: position allocation, thematic diversity, already-reading exclusion.
- HOME-05F: revisioned admin policy and rollback.
- HOME-06: aggregate-only comparative experiments; no individual attribution or invented uplift.
- HOME-07: load acceptance and degradation.
- HOME-08: visual/mobile/accessibility acceptance.

Required gates: exact-head CI, PostgreSQL and browser acceptance, privacy and ACL negative controls, performance evidence, post-merge exact main. Deployment separate. Do not introduce ML or persisted derived advertising identity for V1.
