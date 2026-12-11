# FUZZ-08A — verified synthetic corpus continuity

Stacked on FUZZ-05/06A and FUZZ-07A. Reuse the existing workflow,
cargo-fuzz/libFuzzer, pinned toolchain and exact locks. No new Rust
dependency, engine, production code, scheduled event or paid storage.

Baseline run 48696208944 (merge candidate ae203c0367c36d4db3933c3bdefd919d0ebd4391)
measured all eight scopes; 2,225 final inputs, 80,000 additional smoke
runs, no reported crashes. Source line coverage by passport scope:
delivery 61/101; manifest 43/46; preview 430/445; encrypted pack
142/412; text 176/184; zip 398/476; docx 97/119; crypto 178/218.
No branch denominator. Not project-wide coverage.

After full smoke and first source replay, minimize a COPY using
cargo fuzz cmin, re-add all original deterministic seeds, and replay
again. Verify exact source/lock, per-input hashes, subset relationship,
all previously covered TOR line identities (LCOV), and nondecreasing
per-file function/region counts. Equal totals alone are insufficient.
If minimization loses coverage or increases size/count, retain that
target's original corpus. This is not exact region-identity proof.
Any invalid snapshot, replay error or retention-budget breach fails
without publishing a new cache. Original successful-run artifact and
failure artifacts remain separate; no destructive regression cleanup.

Snapshot: manifest.json + eight target directories with bounded
regular files, per-input SHA-256, source SHA and compatibility hash
covering target schema, engine, raw input cap and lock. Limits 4096
files and 32 MiB per stored target, 128 MiB aggregate. Coverage replay
cap raised from 10054 to 14150 to accommodate restored inputs plus
new smoke mutations. Validate everything before merge; preserve
starter bytes and deduplicate by content. Roundtrip into a freshly
generated seed tree runs even on PR. Reject incompatible/tampered
data; absent cache explicitly falls back to seeds. Only main push or
manual main workflow may restore/save the cross-run cache; PRs do
not publish. Serialize main corpus workflows. Unique cache key for
each run attempt and strict compatibility-prefix restoration.

Store verified snapshot as 14-day artifact as well as compatible
main Actions cache. Cache is evictable (not indefinite storage);
this is initial cross-run continuity, not archival durability.
The first trusted main run after acceptance seeds the cache; a
second trusted main run is needed to prove actual restore. No new
schedule until measured costs are reviewed. FUZZ-08B will verify
main restore and retention/regular campaign policy. Permanent
reproducible crash regressions must remain separately tracked;
this package never deletes them.

References:
https://rust-fuzz.github.io/book/cargo-fuzz.html
https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching
