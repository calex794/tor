# HOME-05E2B2 — homepage allocation wiring

The PostgreSQL homepage now reserves typed canonical IDs before creating
organic cards. A mixed strip with actual editorial positions takes precedence
as one allocated row, including its separators; otherwise the strict lower
editorial selection is reserved before organic allocation. The remaining
mixed inventory is selected with a bounded SQL exclusion list. Do not remove
cards from the allocated promotional row. If a strip campaign becomes active
while a featured placement has already been selected, discard the conflicting
strip, not its individual cards.

Optional shelf selection and promotion priority run concurrently. Optional
cover work retains the balance of its 200 ms I/O budget independently of
unrelated operations; editorial selection and covers retain the existing
bounded 400 ms editorial window. The two budgets are not an end-to-end
latency guarantee. Organic and editorial render paths run concurrently after
the reservation step. No migration or enablement.

Tradeoffs: an actual promotional row can use all of a tiny eligible inventory
whereas an organic-only strip may disappear entirely when other shelves use
all eligible cards. Genre candidates are conservatively reserved even if a
genre's display limit prevents rendering some of them. A campaign hint adds
one bounded database query; a changing or ineligible campaign can cause a
second bounded mixed selection. Strict fallback has a 100 ms selection budget.

Acceptance still required: full Rust/PG/browser CI, global rendered canonical
ID uniqueness with active/paused promotions, valid observation proofs,
sparse and dense inventory, and p95/p99 latency with all flags enabled.
The new reservation unit tests do not replace browser acceptance. Do not
merge or deploy the stacked candidate before these checks.
