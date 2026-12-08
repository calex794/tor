# DROP-U1o: inactive physical selection

Refs #1613. A missing selection is generation 0 / canonical SINGLE.
Each actual switch advances exactly one generation. A PACK selection must
match the same committed candidate member, registered object and immutable
edition; NULL pack means SINGLE, not a deletion or revision rewind.
Stale CAS fails, and PACK -> SINGLE -> PACK is distinguishable by generation.
Catalog range reconstruction verifies exact attached identity and geometry;
the range provider verifies actual ciphertext SHA. Neither constitutes an
entitlement. No reader, signer, worker or GC consumes this selector yet.

Real PG18/MinIO verifies concurrent first promotion, independent neighbor,
missing and mismatched identity, exact reconstructed Range, stale rollback,
direct SQL generation skip/delete denial, rollback/reselection/ABA rejection
and original SINGLE byte retention. The fixture uses an already changed
FREE member alongside a PAID neighbor; no production tariff switch.

Before live use, require independent reproof of the target, an explicit
rollout fence, a bounded server-only decrypting source that rechecks both
placement generation and C/D authority after I/O, and rollback/retention
coverage for every consumer. Do not select or delete production bytes.

## D-001 retention review

The candidate member and selection foreign keys are both validated exact
edition RESTRICT edges, explicitly classified as physical storage metadata
in the installed-schema inventory. They do not authorize any reader.
Both hold released encrypted editions already referenced by immutable
release/manifest receipts. Neither permits removing old SINGLE bytes,
legacy editions or candidate packs. The new candidate and pointer lifetime
must be reconciled with retention/GC before physical retirement is enabled.
