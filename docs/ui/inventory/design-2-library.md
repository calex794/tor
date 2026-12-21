# DESIGN 2 — D2-01, first slice

Source: approved TOR_reader_library_v10.html, original interactive prototype.
Main base: 51fc70a262fdefead9e9b85ff02166b48ed8b3c3. S007 / C-08 / H interface.

Existing saved shelf, explicit manual states, independent favorites,
all-book union, completion history, age authorization and keyset paging
are reused; no migration, SQL contract, purchase or access change.
Expose the existing saved filters as native navigation links, distinguish
resume from manually marked "Читаю", use "Приобретения" in the sidebar.
Keep one aria-current per navigation, including combinations of filters.
The approved prototype uses a list of recent visits; the current history
is factual first completions, not invented visits. Preserve that boundary.

All-book and history cards now use the same confirmed public cover helper
as the rest of the library, with the existing bounded/deduplicated cover
lookup. Ordinary/pending deletion never requests a public cover. History
links still target the book; do not manufacture a pinned paid reader URL.
Responsive rows reserve an explicit cover column and allow text to wrap.
No new SQL query type or storage dependency.

Acceptance: existing C08 disposable PG/HTTP fixture (including isolation,
live age and revoked session), unit tests for active navigation and cover
eligibility, existing reader-browser native GET path and 320/390/1440
navigation bounds. Pending exact-head CI and screenshot review.

Remaining D2-01: compare populated cards and all read models to prototype,
translator metadata and stable nickname geometry, progress and counters
from real facts, favorite and subscription controls, query selection cost
and exact history scope. Do not mark the entire package accepted.
