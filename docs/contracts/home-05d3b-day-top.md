# HOME-05D3B — day top SSR shelf

Opt in at application construction with TOR_DAY_POPULARITY_ENABLED=1.
Default off; no deployment or environment mutation in this change.
Share one DayPopularityCache per application state, including clones.
The day shelf reads only the live filtered rank (12 cards), not editorial
campaigns or a fresh aggregate query. Keep existing no-store and CSP rules.
A cold, expired, failed, or empty snapshot yields an empty wrapper and no
heading. Demo mode never fabricates popularity.

Allow at most 150ms for live card hydration and a 200ms total optional
I/O budget for the shelf including cover checks and optional CDN projection.
Cover failure falls back to native placeholder/proxy; optional errors cannot
turn the existing core homepage into a 503. These are configuration limits,
not measured latency. The existing base page retains its normal behavior.

SSR uses the existing escaped public card renderer and organic home observation
issuer; no script or tracking channel added. The new day wrapper is part of
the existing home-order allowlist. Preserve an exact valid five-shelf saved
order and append day; reject malformed orders. Disabled/empty shelves have no
visible controls. Moving nodes must preserve proof and keyboard behavior.

Required: existing CI, renderer and home-order regression tests, exact-head
PostgreSQL and browser acceptance with the flag enabled, and 100k/1m load
evidence before rollout. The underexposed recommendation shelf remains separate.
