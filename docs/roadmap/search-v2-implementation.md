# SEARCH-V2.1 — first production candidate

Independent shared-header slice, based on the approved SEARCH-V2.1 mock and CATALOG-V5 layout contract. The full search page remains the existing /catalog route. Do not copy the prototype's invented catalogue or demo account switching.

- Same bounded session identity read now supplies the real safe display name. No extra profile query, private email, or arbitrary browser-provided identity. Signed-in HTML and suggestion responses are no-store.
- Fixed desktop profile slot, same grid columns for shorter/longer names, full title tooltip and avatar-only mode at <=900px. Mobile search is a full second row.
- Native GET form with no-JS fallback, plus a debounced quick search using the existing live-session catalogue repository. Eight results maximum, no exact count, bounded cover lookup, abort and sequence guard, DOM text insertion, keyboard selection and Escape. No suggestions for fewer than two characters.
- Strict script-free reader/account/book policies are NOT relaxed. Where the existing appearance script is not allowed, the native form remains usable.

## Outstanding
- SEARCH-V2-META: original and alternative titles, genuine rating and chapter count, translator lookup, server-side relevance and keyboard-layout/typo corrections. No invented metadata in this slice.
- SEARCH-V2-RECENT: account-scoped, bounded recent searches with individual deletion/clear, eligible cached popular results; do not log individual keystrokes or allow prior restricted results to leak after logout/revocation.
- SEARCH-V2-CATALOG: depends on the CATALOG-V5 native facets, actual reader state, correct counts, age scope and URL restoration. Reuse /catalog rather than add another catalogue.
- SEARCH-V2-ACCEPT: CI on the exact candidate, PG permission revocation, basic/adult/proadult, per-account cache isolation, real desktop/mobile/light/dark and no-JS, race cancellation, bounds, and query/resource measurements. No main merge or production rollout.

## SEARCH-V2.1-02: actual indexed prefix and alias matching
- Existing primary title/author FTS vector and S019 trigram alias expression, literal escaped substring (three-character word minimum), exact and prefix main-title priority. Returns original title or matching alternate plus the authorized age marker. Four concurrent repository reads per process, 200 ms SQL and 25 ms lock timeout, 350 ms outer bound; cover lookup separately bounded. No new index or migration.
- Repository fixture exercises prefixes, aliases, literal wildcard escaping, basic-only/revoked visibility, and eight-item cap. Requires actual PostgreSQL CI; no latency claim yet.
- Full /catalog retains its existing matching and sort policy until unified catalogue query acceptance; a prefix-only/alias-only suggestion may not yet appear in full results. Do not describe the approved full search standard as completely shipped.

## SEARCH-V2.1-03: shared matching contract
- The same static SQL predicate now feeds eight-result quick search, numeric and lexical forward/backward catalogue pages, and the exact filtered count. Retains the old one-character full-search behavior; the header requires two characters. Uses the existing indexed title/author vector and escaped S019 literal alias matching for terms with a word of at least three characters. No migration or new dependency.
- Real PG regression checks the same matching IDs, count, all four legacy sort modes, reverse cursor restoration, and hold revocation. Registration of the fixture moved out of the 1000-line integration test root rather than relaxing the architecture check.
- Full-result ordering is still the existing catalogue sort, not the quick suggestion relevance priority. Full filtered count still needs performance acceptance. Ratings/chapter counts, keyboard-layout correction and account-specific history remain separate work.
