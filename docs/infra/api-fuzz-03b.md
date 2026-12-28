# FUZZ-03B — import and authenticated envelopes (draft)

Stacked on FUZZ-03A #1739 at 5275a633ac629f2d2b384d4d29fdfcaf07c77b2d. FUZZ-03A has two successful 40,000-iteration campaigns; acceptance also requires dependency fix #1741 and full CI. Do not merge this draft before its parent is accepted and this stack is synchronized to main.

Four new in-process targets call the real tor-books and tor-storage APIs:
- import_text: canonical TXT/MD parse, normalized line endings, bounds and unique numbers, strictly ordered append eligibility, book/mode-bound preview fingerprints.
- import_zip: raw ZIP bytes and generated stored ZIP with valid CRC/offsets around mutated chapter bytes; UTF-8/CP1251, malformed path/unsupported member rejection, accepted text must parse canonically.
- import_docx: raw DOCX and valid ZIP around mutated document.xml, no filesystem extraction; bounds, deterministic output, unsafe paths denied. Raw DTD/entity seeds exercise rejection.
- crypto_envelope: synthetic keys only; production seal and rewrap, independent AEAD/GZIP roundtrip checks, digest/identity binding and rejection of altered ciphertext, wrapper, wrong object/key and identical KEKs. Arbitrary wrapper bytes checked against AEAD. Production RNG remains intact; byte output is not deterministic, semantic assertions are. Does not expose or call private registered chapter/asset opener, exercise production keys or certify the underlying AES implementation.

54 deterministic seed files, eight targets, existing per-target input/time/RSS bounds and ASan. Maximum 80,000 runs per campaign; actual counts require CI. The tor-books crate includes SQLx and Axum in its compile graph, but only pure in-process parsers are invoked: no database, network, extraction to disk, service credentials or production traffic. Root manifest/lock and production code are unchanged. Extra fuzz-only direct dependencies use exact versions from root. The expanded isolated lock is the exact Cargo-generated candidate from diagnostic run 48672232901 (SHA-256 86bde49d1f6c0e387662585353a66180ea67f061f618322e4b86362190afbda3). Temporary diagnostic removed; locked compilation and offline campaigns must pass. No security/workflow guard is bypassed.

Next: rerun all gates, accept the parent and retarget this PR to main, and extend to Zstd frame and private opener coverage with an appropriate internal test boundary. No local compiler acceptance claimed.
