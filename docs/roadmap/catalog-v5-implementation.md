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

## CATALOG-COMPLETE candidate
- One existing catalogue query/count/keyset contract extended by bound, validated repeated facet selections; includes exclusions, original language, public translator/handle, live age options, chapter and PC chapter-price ranges, free/paid metadata, project status, and actor-scoped library predicates. No second catalogue or schema change.
- Public safe owner handle/display name is used as translator attribution; private team membership is not exposed. Exact owner name or handle is searchable in the shared discovery predicate. Team credits remain subject to a separate public-attribution contract.
- Page-scoped live card metadata provides real rating, chapter count, translator, age, original title/language, description, status and reader state. New chapter badge counts scheduled released chapters newer than saved reading position, not historical imports. No fabricated zero ratings or private state for guests.
- Contextual facet counts use one optional bounded aggregate, or existing transactional basic catalogue counters for unfiltered guests. For large filtered sets/timeout the numeric hints are omitted, not estimated. Native multiple-select controls work without JS. Old single-select inputs remain as compatible shortcuts.
- Remaining acceptance: exact-head CI and representative advanced-filter latency, public team attribution, richer rank modes from FLOW, searchable custom multi-select visual parity and cross-device reader history. No deploy.

- Advanced page/count reads use a four-slot shared concurrency limit and 500/800 ms SQL statement deadlines; page metadata is limited to selected IDs and contextual counts to their own short budget. The browser test exercises real repeated genres, exclusion, free/price/chapter intersection, metadata, native selected values and unauthorized age parameters. Exact-head tests still required.
