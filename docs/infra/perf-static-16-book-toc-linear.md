# PERF-STATIC-16 — linear book TOC decoration

C-03 / H-02 / H-05, baseline 4327f4093ff94a991599c5583ebc03e89d31a264. No design or route
change. The public book page already has a bounded reader-state projection
and a batch of verified purchase links. Previously, for every completed
chapter and every eligible purchase, String::replace traversed and allocated
the whole generated HTML. The owner TOC also used repeated linear lookups.

Use a request-local HashSet and HashMap, preserve the first positive
purchase ID, and intersect with the visible paid chapter list. Emit completion
attributes and read buttons in one linear pass through the existing canonical
server-generated TOC markers; keep all owner edit markers and escape semantics.
Guest/no-decoration path returns the existing String without copying. No
additional SQL, public metadata, authorization, signer or cache changes.
Keep pages.rs unchanged to avoid the concurrent global UI PR #2183.

Expected complexity: O(B*(C+P)+N*P) -> O(B+N+C+P) average,
where B is input HTML bytes, N page chapters, C completed IDs, P purchase
links. Output size is additional. No measured latency/CPU/RAM gain yet.
This optimizes decoration, not every HTML/template step.

Tests: existing verified visible-purchase and upcoming chapter cases plus
200 chapter exact markup parity, duplicate/invalid/foreign purchases, free
rows, escaped text, noncanonical marker IDs, no-decoration identity. Existing
real PG/Chromium book/owner reader regressions remain required.
