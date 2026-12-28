# SEO-TAXONOMY-01: canonical public genre, tag and fandom views

Reuse the existing GET /catalog, normalized B/F taxonomy, authorized SQL, exact
count, metadata batch, covers, SSR and keyset navigation. No new catalogue,
taxonomy storage, migration, collector, edge path or crawler exemption.

* A canonical topic is exactly one normalized genre, tag or fandom parameter,
  URL-encoded using the existing canonical component encoding. Mixed facets,
  unknown parameters, sorting, cursors, search, age, personal filters and
  alternative encodings stay ordinary non-indexable catalogue views.
* Book detail and catalogue chips link to the same topic identity. Invalid
  legacy labels are rendered as text rather than links.
* A nonempty canonical topic receives a visible H1, title and description.
  The presentation works regardless of whether SEO is enabled.
* Indexing requires existing public book SEO readiness, trusted HTTPS origin
  and explicit TOR_SEO_TAXONOMY_ENABLED=1. The rendered first page must be
  anonymous and contain at least five actual BASIC public cards with released
  chapters. A personalized response, sparse topic, disabled mode or missing
  origin stays noindex. No paid text or entitlement changes.
* The five-card threshold is an initial rollout quality guard, not a search
  engine rule. Paid-only books can contribute public metadata if they have
  a released chapter; no paid body is exposed. Lowered availability disables
  indexability on the next render. No extra DB queries are added.

The sitemap index includes three independently bounded topic shards only while
both book SEO and taxonomy SEO are active. Each shard checks up to 1,000 candidate
labels ordered by reference count then name, and rechecks the first 20 anonymous
BASIC books and released chapter evidence in a single bounded metadata query.
This is deliberately initial coverage, not an assertion that all topics are
included. A timeout is HTTP 503; no stale map or private chapter text is served.
SEO-TAXONOMY-02 adds per-topic search aggregates to the existing FLOW-07
report. Both provider parsers admit only the exact canonical topic URL syntax.
The store rechecks live public publication before keeping a topic; a topic
whose eligibility falls below the threshold is hidden in the report without
changing independent property totals. No raw search phrases, arbitrary
filters, reader identity, or paid text are collected. A new empty
`flow_seo_topic_pages` table shares the existing daily snapshot's foreign key
and atomic replacement. No historical migration or retained page table is
rewritten; old code continues to read the old table. Topic rows are fenced
by the parent's measured_at so a refresh by a previous binary cannot
leave stale topic metrics visible. PostgreSQL checks the
encoded path against kind/name, and the live gate mirrors the first-page
sitemap predicate. The 50,000-provider-row cap and existing SQL deadlines
are unchanged. The ordinary and topic keys are merged before the report's
existing 51-row boundary. Tests use both providers and a Unicode label,
unknown-topic rejection, cursor traversal and live visibility withdrawal.

Acceptance: the live PG sitemap fixture checks all three kinds, five public
books, withdrawal and future-release exclusion, and rejects session scope.
Domain canonicalization/negative cases; metadata tests for each
kind, activation/anonymous/threshold boundaries; existing isolated PG HTTP
test proves the actual topic H1 and guest access gates for all three kinds.
Existing browser and architecture checks remain required. Do not deploy or
enable the new SEO scope before green CI and an operator verification.
