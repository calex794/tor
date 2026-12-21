# TOR 22 DECEMBER — PROTECTION CORE (experimental first slice)

Source: [approved CONTENT PROTECTION plan](https://app.notion.com/p/43c32a84beec81e6b3a2eaefde302cb8), sections 7.3–7.8. Base `51fc70a262fdefead9e9b85ff02166b48ed8b3c3` (merged #2013). Owner C; manifest/lock wiring coordinated in this integration candidate. WM-01/02/03 and initial aligned WM-05 only; not a new reader API or activation decision.

## Representation candidates

The reading-owned pure domain module compares two versioned U+200B carriers: single-position presence, and two-position pairs. HMAC-SHA256 reuses locked hmac 0.12.1 and sha2 0.10.9; distinct scheme byte, domain prefix, fixed big-endian key version, account, chapter and edition; first 128 bits. The caller supplies a purpose-specific 32-byte secret. No secret store, logging, exposed IDs, SQL, S3 or HTTP. This is a deterministic representation for an already-authorized exact plain-text block, never Markdown, HTML or an access decision.

For this candidate choose a conservative subset of positions: isolated ordinary spaces flanked by Unicode alphanumeric characters. This deliberately sacrifices some capacity relative to the exploratory Python carrier. Spread disjoint slots across the eligible sequence, keep consecutive eligible spaces in a pair, repeat each independent bit up to three times. Budget at most 384 insertions and respect both current 50k scalar / 200k byte wire ceilings. Short or full-limit text may have zero or partial capacity. LAB limits apply to an offline microbenchmark only.

Paired: first marked = 0, second marked = 1, neither = erased, both = conflict (or invalid over-budget representation); contradictory repetitions remain conflicts. Single-position missing marks never count as certain zeros; positive observations are biased, so the pair comparison API refuses single-position evidence. No automatic attribution, thresholds or sanctions.

Known-insertion projection keeps the genuine source U+200B, maps display UTF-16 boundaries to canonical offsets and rejects split surrogate pairs and mark-only ranges. Extraction is strict byte comparison with the known exact canonical alignment, accepting optional additions only at selected slots. A partial pair contributes no evidence. Unknown-offset fragments use an exact carrier-free substring search, reject repeated matches (including overlaps), map to canonical UTF-8 bytes and revalidate the original observed bytes. Genuine source controls inside the range must survive; ambiguous edge controls fail closed. Normalization other than the carrier-only location search, arbitrary edits, and fuzzy matching are not supported. No extracted evidence is an identity decision.

## Acceptance and remaining work

`cargo test --locked -p tor-reading domain::watermark` exercises independent synthetic HMAC golden vectors, 192 paired corpus/account combinations, single-position presence, erased/conflicting evidence, aligned fragments, exact budget and UTF-16 boundaries. Pure Rust unit tests are appropriate for this isolated algorithm; database/browser integration follows DELIVERY. Current normal CI must still pass on the exact candidate. No local Rust compiler was available for prior execution.

WM-04: reproduce independent performance measurements, CPU/RSS and gzip/Brotli, including the agreed larger offline corpus. WM-05: exact unknown-offset fragment alignment and repeated/overlapping match rejection are implemented, pending CI. Copy/conversion formats, edited fragments, and collusion/error rates still open. Repeated bits do not increase the independent count. Complete stripping defeats the carrier. The final scheme and activation are not approved.

WM-06/07, WM-08/09/10 are separate DELIVERY and INTELLIGENCE work. No reader path calls this module, no schema/config/route/entitlement changes, no persistent copies and no VPS work.
