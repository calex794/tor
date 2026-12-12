# HOME-05C2 — library and strongest-topic retrieval

Use the latest 20 explicit bookmark rows, read through the existing
(user_id,id DESC) index. Apply live recommendation visibility and hide gates.
A ranked book cannot vote a second time through the library. Each bookmarked
book contributes at most one vote per distinct term, with a total library
contribution capped at 2 per term. Five ranked votes plus the library cannot
exceed the explicit favorite weight 8. No reading-history or purchase signal,
no new persistent derived profile, no collection or financial side effects.

For each genre/tag/fandom dimension identify the highest-weight terms (only
weights above 1). Reserve up to one quarter of the organic candidate budget
for their indexed overlap, before ordinary match truncation. Preserve the
remaining preferred, recent and rotating exploration budgets, and disjoint
editorial classification. Both directions of the rotating cursor exclude
duplicates; an unused reserve flows back into ordinary matches. Direct book
predicates match the existing partial GIN indexes. All selected candidates
still pass the original live rights, exclusion and session gates.

This is bounded candidate retrieval, not an exact global sort by composite
score. The final score still uses all retained topics inside the 512-candidate
pool. The planner may choose other access paths; 100k/1M EXPLAIN, saturation
and latency evidence remain necessary. Test weak-vs-strong catalogue density,
bookmark deletion, ranking deduplication, cap, hidden/held books and session
isolation. No new migration, paid activation or deployment.
