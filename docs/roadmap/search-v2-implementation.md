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

## SEARCH-FINAL: simpler metadata and correction
- Quick suggestions now select eight authorized rows before fetching public chapter counts and the real work-star average in one bounded SQL read. Chapter visibility and current-publication rules match the public TOC. No ratings are fabricated when there are no votes. Paid visible chapter metadata is counted, but no text is read.
- A submitted, unfiltered first-page search with zero results offers a literal corrected query. Try a deterministic RU/EN keyboard-layout swap first, then the existing S019 trigram operator in a short, shared-budget query. No fuzzy search on keystrokes or silent correction; no new dependencies or indexes.
- The current exact count and search queries still require the existing full CI and representative load acceptance. Account history, cached search-opening popularity, full-result relevance and the signed-in interactive CSP integration remain outstanding.

- Empty quick search uses the existing optional daily-popularity cache with live basic visibility and reader exclusions; no popularity aggregation is added. Its accurate label is “Популярные книги”, not a claim about search frequency. Cold or disabled cache: no fake cards.
- Ten confirmed queries, removable individually or together, are stored in sessionStorage under a namespace derived from the verified account ID. Guests have no history. This is tab-local UI separation, not cross-device persistence or a server security boundary. Signed-in restored pages revalidate via reload.
- Home and catalog can execute the exact SRI-pinned existing appearance/search asset under their restrictive policy; no blanket script-src self or inline exceptions. Other script-free pages retain the native GET form.

- One fixed relevance CASE (exact title, title prefix, title words, alias substring, remaining match) shared by eight suggestions and the catalogue's new relevance sort. The existing composite cursor now carries a bounded rank/key and ID; both directions use the same expression. Header submissions and “all results” explicitly request relevance, so legacy catalogue URLs keep their original ordering.
- Acceptance remains necessary: real PostgreSQL fixtures, browser session isolation and CSP, catalogue V5 integration, and representative load. No separate engine, new schema, or migration added. The existing rank cache is a reading-popularity source, not a new search-frequency metric.

## SEARCH-ACCEPT / CATALOG-V5
- Reconcile the V5 native catalogue layout with shared matching, relevance, correction, and view-preserving pagination. The accepted cards keep genres instead of author text; HTTP acceptance exercises the actual author query and authorized book link. Reset facets without discarding the query or view.
- Fix three observed V5 CI issues: the intentionally visually hidden semantic H1 is checked separately from visible heading typography; the real paid-reader stylesheet order includes the new scoped CSS; the HTTP author/genre test verifies actual authorized results rather than requiring removed card text. No reading/payment assertion is removed.
- Keep both original PR histories; combined acceptance is required before either change can be considered released. No production deployment.

- UI-01 test DOM now models multiple listeners and an absent search form; the original preference assertions must still pass. Reuse the latest independently corrected CATALOG-V5 test baseline, not its superseded revision.

### Combined candidate follow-up
- Apply all 16 rustfmt hunks reported by the exact combined revision's preflight; keep the private theme-cookie regression's original assertions and model multiple DOM listeners.
- Fix the catalogue browser assertion to use the script's existing boolean assertion helper. Retain all accessible-heading checks.
- The registration/publishing acceptance now checks the exact published book link in the gallery and in the combined author/genre query, rather than expecting the original author text on a V5 card.
- The prior combined candidate passed HTTP load, Rust fuzz smoke and Cargo-perf. Full integration did not reach runtime tests because preflight failed. The separate catalogue historical-browser run also hit a container registry rate limit; do not treat that as application failure or loosen required CI.
