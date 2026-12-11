# FUZZ-06A — strengthen eight actual targets

Changes extend passport PR #1749 to avoid another parallel package.
Eight existing libFuzzer targets, same engine, ASan and 16 KiB smoke cap,
same seed corpus of 54 files and same locked dependencies. No production
changes. Deterministic boundary controls run first as release library tests
with the same isolated locked workspace; then instrumented campaigns run.
These eight controls are not ASan coverage evidence or extra fuzz iterations.

- delivery_contracts: Exact i64/UUID/secret and nanosecond TTL endpoints in quality_contracts; arbitrary fractions and both object kinds. Remaining: Actual grant construction, entitlement, URL signing and storage-specific maximum size remain separate.
- reader_manifest: Independent grouping model for every input; explicit 199/200/201 paragraphs and 99999/100000/100001 UTF-16 units. Remaining: Browser parity, tor-reading progress validators and DB revision/entitlement remain outside target.
- reader_preview: Positive safe links, negative URL grammar, failing encoder, exact 50000/50001 scalar bounds and plain guest prefix controls. Remaining: HTML oracle remains restricted-string based; independent grapheme and full browser semantics still needed.
- encrypted_pack: Variable 2–8 members per mutation, exact 0/1/4096/4097 member controls and invalid bucket. Remaining: Exact total pack bytes, catalog construction and S3 metadata/stream behavior remain untested.
- import_text: Always-valid generated two-chapter fixture with exact chapter fields; 500/501 chapters, 50000/50001 body scalars, 700000/700001 bytes, filename 128/129 bytes. Remaining: More grammar diversity, independent filename acceptance and transactional no-overwrite remain.
- import_zip: Known three-member stored/deflated archives with natural ordering and expected bodies; 100/101 members and case-folded duplicate rejection. Remaining: Exact compressed/uncompressed/ratio limits, symlink and broader structural variations remain.
- import_docx: Known Word XML with exact paragraph/tab/break output on every mutation; explicit DTD/missing-member rejection and 256/257 entries. Remaining: More structured XML, exact node/size/ratio limits and external relationship fixtures remain.
- crypto_envelope: Independent serialized chapter/wrap AAD comparison, varying version IDs, exact plaintext scalar and UTF-8 byte limit controls. Remaining: Private registered chapter/asset opener, keyring selection and authenticated malformed GZIP remain.

CI must demonstrate actual compilation, all eight controls, and successful
campaigns. These proposed assertions are not a claim of discovered defects.
If a control fails, reproduce and distinguish oracle error from app defect;
do not weaken production rules for tests. The private registered openers,
all large archive/decompression limits, browser parity and transaction
behavior remain outside this tranche. Next measure source coverage under
FUZZ-07 after exact-head acceptance; preserve outstanding inventory review.
