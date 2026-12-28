# FUZZ-04B1 — first manual trust-boundary traces

Source baseline e835c05eb0be2c764cf24fe89e18b43f833a008c (FUZZ-03A accepted). Review
13 selected high-impact families, based on actual source bodies,
not lexical matches alone. The structured registry is
`docs/contracts/fuzz-boundary-review-v1.json`. Every row identifies
origin, source anchors, current limits, related libFuzzer targets, gap
and proposed test boundary. No complete-coverage status is allowed.

| Family | Current evidence | Remaining coverage |
| --- | --- | --- |
| import_preview | partial (import_text, import_zip, import_docx) | Direct pure parsers exercised in #1743. JSON/base64 dispatch, ambiguous field combinations, actual request limits, authorization and confirmation are not established by those targets. |
| import_staging_worker | partial (import_text) | Parser coverage does not exercise claim epoch, replay/cancellation, remote truncation or atomic publication. |
| chapter_media_upload | missing | No existing libFuzzer target directly exercises production raster validation/decode. Crypto integrity is not media parser coverage. |
| cookie_csrf | missing | Previous HTTP authorization checks are not a coverage-guided test of header parsing, token grammar or policy combinations. |
| encrypted_pack_range | partial (encrypted_pack, delivery_contracts) | Existing targets cover pack layout, frame identity and digest invariants, not provider response metadata and stream behavior. |
| free_pack_zstd | missing | Encrypted PACK layout target does not decode Zstd; remote stream and post-read authorization are separate. |
| registered_chapter_open | partial (crypto_envelope, encrypted_pack) | Envelope fuzz target checks production seal/rewrap and independent AEAD/GZIP roundtrip. It does not invoke this private opener. |
| registered_asset_open | missing | Chapter envelope and PACK targets do not invoke the registered asset opener or establish raster decode safety. |
| browser_grant_decode | runtime_specific | Rust targets cannot execute these JavaScript paths. Browser regression results are separate evidence, not libFuzzer coverage. |
| browser_verified_source | runtime_specific | Not exercised by direct Rust reader manifest or crypto targets. Browser stream and header parsing remain runtime-specific. |
| mail_feedback | missing | Rust verifier and Python event reduction are distinct; neither is an existing libFuzzer target. Durable event replay requires DB tests. |
| edge_proxy | runtime_specific | Example configuration is not proof of deployed settings or actual network behavior; implicit methods and middleware still pending review. |
| operator_restore | runtime_specific | Only selected script boundaries reviewed; do not claim complete backup/restore or CLI audit. Rust libFuzzer does not execute shell scripts. |

The three import targets and crypto envelope completed their first
full campaign in stacked PR #1743 (80,000 runs across eight targets);
#1743 is now retargeted to main and awaits exact-head acceptance.
The registered chapter/asset openers, Zstd decode and media decoder
are distinct production paths, not covered merely because pack layout
or crypto seal tests pass. No production interfaces widened for fuzzing.

Use cargo-fuzz/libFuzzer for Rust in-process code. Browser, proxy,
Python and shell behavior require existing isolated deterministic
integration/contract tests rather than a second engine or a claim of
Rust coverage. No live network, database, restore, customer data or
production keys in fuzz campaigns.

The architecture tests verify source anchors and target provenance.
Anchor presence is a drift alarm, not a call-graph or authorization
proof. The remaining 485 route bindings and 284 candidate groups
must be reconciled with source traces and documented exclusions;
do not subtract family count from these different denominators.

Run:
    python3 -m unittest discover -s tests/architecture -p test_fuzz_boundary_review.py

Next: review authorization/entitlement and commerce paths, reconcile
actual HTTP bindings and lexical groups, complete frontend/edge/
worker/operator inventory, then write exact target passports and
measure source coverage. No new Rust dependencies, app changes,
workflow changes or engines.
