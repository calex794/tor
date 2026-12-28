# HOME-05E2A — organic homepage allocation

## Contract

- For the PostgreSQL homepage, select authorized optional cards before SSR. One request-local set of canonical IDs allocates discovery, day, rising, releases, latest and then genre candidates, in that order. Stable order within each source is retained. The user's visual order remains separate.
- Base shelves fetch up to 24 previously authorized rows; display at most 12 each. Optional day and discovery retain their existing maximum of 12 retrieved rows; duplicate candidates can shrink those shelves. Genre candidates come from remaining authorized latest rows, capped at 12, with up to three distinct genre headings and four cards per heading. Multi-genre books appear only once.
- No new eligibility bypass, queries per card, migration, tracking event or cache. Only allocated cards reach their SSR renderer and observation issuer. Genre candidate covers use the existing bounded base batch (at most 48 IDs, below the existing cap of 100). Optional selection and cover work retain the 150/200 ms deadlines; base work between selection and attachment can consume optional cover time. Do not retry on deadline or fill from unauthorized inventory.
- Separate editorial promotions are still attached by the existing path and can repeat an organic book. That cross-source exclusion is HOME-05E2B. No claim of global homepage uniqueness yet. Existing demo renderer stays outside PostgreSQL allocation.
- Regression tests cover stable priority, duplicate input, bounded reserve, sparse inventory, and SSR genre overlap. Full Rust/PG/flag-enabled browser CI and latency acceptance remain required.

## Acceptance

- Organic SSR IDs are unique; no proof for discarded organic cards; all existing authorization filters remain intact.
- No increase in database request count solely for allocation. Cover batch remains bounded.
- Measure optional cover availability, shelf fill rates and p95/p99 latency with flags on/off. Underfill and loss of optional cover time must be measured rather than assumed acceptable.
- Do not merge this stacked draft before predecessor acceptance and full HOME-05E2B integration.
