# HOME-PERF-18 — full-pool A4 ordering regression

M9b selected-ID hydration uses a different SQL plan and may return the
same rows in a different order. A4 sorts input indices by book identity
before grouping owners and drawing weighted candidates. Test the actual
allocator and actual PacingSnapshot at the 512-candidate bound rather
than relying on the small existing reversal test.

Four owner distributions (16 owners, all unknown, 480 concentrated
on one owner, one owner per book), 256 editorial and 256 organic
candidates, neutral/current/stale pacing, four seeds including signed
64-bit endpoints, and three deterministic permutations = 144 exact
ordered allocation comparisons. Each comparison includes selected
candidate identity, weight, source, associated synthetic campaign
receipt, owner-cap relaxation and spacing relaxation count. Verify
40 distinct cards, at most 10 editorial, no paid cards, valid owner
cap, and exact all-unknown relaxation. Changed campaign revisions,
ineligible pacing, unknown observations and stale observations are
included; ensure the current pacing fixture actually changes weights.

Test-only module, no production algorithm, query, migration, policy or
deployment change. This is a compositional regression of A4 and pacing,
not an end-to-end comparison of actual PostgreSQL rows or browser
markup. The separate #1813 hydration experiment checks complete SQL
candidate rows; actual end-to-end fixed-snapshot allocation parity and
mixed-catalogue refresh/load acceptance remain required before M9b
promotion. No speed or production capacity claim.
