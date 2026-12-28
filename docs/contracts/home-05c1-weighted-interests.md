# HOME-05C1 — request-local weighted interests

First slice of HOME-05C. Trial V1 coefficients, not measured uplift or SLA.
An explicit favorite contributes 8; each of the top five live ranked books
contributes one vote per distinct matching term. Duplicate labels never add
votes within a book. A term is capped at 8. Keep the 128 strongest terms per
dimension (lexical tie-break). Match a candidate by the maximum weight in each
of genre, tag and fandom; sum them (0–24). Zero is unknown, not a dislike.

For four of five feasible draws the strongest positive match wins before the
existing campaign/organic lottery weight. Every fifth draw remains open.
Hard source limits, exclusion/ACL predicates, owner feasibility and spacing
remain ahead of scoring. Equal score uses the existing seeded weighted lottery.
No paid activation or analytics subject, new storage, migration, or user ID in
allocation. Guest empty profile keeps the neutral lottery.

Existing bounded binary candidate retrieval is unchanged; score only returned
candidates (at most 512). Thus stronger matches beyond that pool are not yet
guaranteed. Library signals and indexed retrieval of high-score candidates
are deferred to HOME-05C2. Validate weighted profile, duplicate resistance,
guest/owner/source controls and real PostgreSQL/browser/load evidence before
acceptance. This is not a deployment claim.
