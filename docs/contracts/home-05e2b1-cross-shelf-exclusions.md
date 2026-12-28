# HOME-05E2B1 — cross-shelf exclusion port

The mixed shelf must exclude previously reserved canonical IDs from both the
editorial and organic candidate pools, before pool limits and weighted
allocation. Filtering the final 40-card order would break editorial spacing
and owner feasibility and cannot provide honest backfill.

`HomeShelf::cards_excluding` takes request-local positive book IDs, capped at
100 (the maximum six organic shelves × 12 is 72). Existing callers pass an
empty slice; a store that cannot support nonempty exclusions fails closed.
PostgreSQL uses a bound bigint array in a nonmaterialized CTE, retaining the
existing live eligibility, rotation, pacing, reader interests and allocator.
No additional database roundtrip or schema change.

The regression adds both an occupied promotional and organic ID to a
60-book fixture, then checks the 40-card refill, hard exclusions,
owner ceiling and nonadjacent promotional positions. Invalid ID is rejected.

This is an isolated port, not yet a homepage behavior change. HOME-05E2B2
must wire typed IDs before SSR, support the strict lower editorial fallback,
and choose a priority policy that does not starve promotions or organic
shelves in a sparse catalog. Do not remove post-allocation separators.
Current integration/browser/latency acceptance remains required.
