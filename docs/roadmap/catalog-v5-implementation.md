# CATALOG-V5 — approved visual standard

First independent candidate on main: bounded SSR catalogue shell, sidebar and native GET view selection. No mock data, new database queries, scripts, migrations or changes to visibility. Existing session digest, per-statement age gates, keyset paging and FLOW identity remain the authority. Original author removed only from catalog cards; authorized genres displayed. Title limited to two lines.

The view query accepts grid/list/covers (the existing appearance preferences include large covers), or defaults to the existing preference. The explicit view is preserved by pagination, filter removal and reset; no JavaScript needed. Selecting view and submitting resets to the first result page.

## Remaining acceptance and implementation
- CATALOG-V5-META: one bounded, authorized batch for ratings, translator, age labels, chapter count, alternative title, original language, description, status and last release. No fake ratings, no N+1.
- CATALOG-V5-FACETS: positive/negative multi-facets, price and chapter range, translator, separate original/translation language and correct contextual facet counts. No whole-catalog scan on every change.
- CATALOG-V5-AGE: derive the visible options from live session authority. Basic users see neither restricted choice; Adult users see 18+ but never 21+; ProAdult users may see both. Reject unauthorized query parameters server-side before result, suggestion or count reads. Never trust a browser control or cookie preference as permission.
- CATALOG-V5-RANK: reuse accepted HOME/FLOW rank and real last release projection; stable keyset order, no new parallel rank authority.
- CATALOG-V5-READER: bounded real library states and new-chapter counts; guest markup never includes private data. Preserve return navigation and saved view with existing appearance mechanism.
- CATALOG-V5-ACCEPT: browser 1440/768/390/320, light/dark and no JS, guest/18+/21+, revocation and malicious query combinations, cursor parity, bounded latency/SQL/resource evidence. Do not weaken existing CSP or cache policy.

This is not the complete V5 port; only supported filters and real metadata are displayed in slice 1. No production deploy.

## CATALOG-V5-02 candidate
Age filtering uses independently resolved live grants and fixed SQL conditions on both cursor directions and total. Metadata is fetched in one additional SQL batch for the bounded page, repeating the visibility gate. Work rating is the primary card badge; translation rating appears in the expanded list. Only actual published chapter counts and first release dates are shown; the list excerpt is capped at 1200 characters with a link to the full book. Creator names follow the existing public-name redaction. Cost of aggregate scans and end-to-end rendering still needs acceptance; no deployment.

Additional native GET facets: original language, project status, bounded all-of taxonomy lists and negative genre/tag lists. Canonical filters survive cursor and removal navigation; the same bound conditions apply to results and exact counts. Comma-separated term entry is an initial accessible SSR implementation, not the finished searchable multi-select. Price, chapter range, translator filtering, contextual counts and ranking remain pending. No new migrations.

### Chapter, payment and translator facets
Chapter ranges use only current public, released, non-held chapters with a canonical publication. The count predicate stops at max+1 or the minimum threshold. Payment options distinguish fully free books, books with any free chapter, and books with any paid chapter. The translator search matches a public owner name or handle on translated projects only, with the existing email redaction. Advanced predicates are bound and applied before keyset pagination and exact totals. Advanced SQL statements use a transaction-local 1.5-second PostgreSQL deadline. If the optional exact total times out, it is omitted rather than replaced with a fabricated number; a timed-out page read fails closed. Production performance and contextual per-facet counts still need acceptance. Multi-term native text controls are retained pending the searchable picker.

## Integrated SEARCH-V2 candidate
The fifth keyset order is relevance; it shares the bound discovery predicate and live age and advanced facet gates in both cursor directions and totals. Explicit query correction is only offered on an empty first-page search without selected facets. Resetting facets preserves the submitted query, sort and view. Combined CI is required before merge; no production deployment.
