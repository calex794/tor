# FUZZ-12A — storage and crypto boundary closure

Stacked on consolidated #1767 at f92ddb317c0eb0f56b64b51ac2e3db6f8dd34321. Preserve all 13 targets and
add 9 compact deterministic starter descriptors (107 total), retaining
the current raw input cap and smoke budget. No new mutation catalogue.

The final existing calibration (run 48863702001) left three storage
survivors: crypto-plaintext-cap, encrypted-pack-cap and
free-sidecar-digest. Reach the real scalar/UTF-8 and member-count
limits in libFuzzer, not solely the existing release unit controls.
Verify full authenticated plaintext roundtrip and exact PACK byte
geometry, then independently reject an unchanged valid sidecar/pack
with an incorrect authoritative hash. Existing mutants remain
unchanged; fresh calibration and normal smoke must validate the fix.
If structured inputs reduce iterations under the unchanged time cap,
report actual iterations rather than claiming the full planned count.

This pure workspace cannot prove PG-gated registered-source and
asset openers, authorization or real object-store read behavior.
Those require the existing isolated PG/S3 acceptance; no production
keys, real books, external network, database or production source
changes are made here. Broader compressed-frame/size/resource and
catalog geometry evidence is still explicit in the passports.
