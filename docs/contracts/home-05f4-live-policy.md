# HOME-05F4 — request-local live home policy

The opt-in server setting TOR_HOME_POLICY_ENABLED=1 activates stored revisions.
The existing TOR_EDITORIAL_PROMOTION_ENABLED emergency stop remains the outer
gate. Without the new opt-in the existing default policy is unchanged.
The admin workspace explicitly distinguishes staged, enabled and stopped modes.

For each eligible homepage request, read the current immutable revision once,
with a 40 ms timeout inside the existing editorial selection budget. Carry
the validated policy value into both priority selection and the second mixed
selection; never reread between them. The next request sees a committed
revision without restarting the server. No user/profile cache or new writes.
If the opted-in read fails, times out or cannot validate the revision, omit the
mixed and strict featured placements. Other independent shelves remain usable.
This is not a fallback to a possibly less restrictive default.

The PostgreSQL mixed allocator consumes the selected slot count, editorial
ceiling, soft owner ceiling, organic reserve and personalization draw share.
A zero personalization setting also skips the optional interest lookup and
preferred candidate ranking. A zero editorial limit disables both promotional
placements; active campaigns are not mislabeled as organic inside the strip.
The separate strict fallback remains limited to four cards and the configured
editorial ceiling. Paid positions remain disabled. No changes to the five-minute
rotation, pacing or book/chapter editorial placements.

The earlier HOME-05E2 fix carries the request's reserved canonical IDs from the
homepage response extensions into REC, excludes them before the catalogue LIMIT,
and retains the whole-page browser uniqueness assertion. REC reservations are
bounded to 116 including the strict fallback and late mixed strip; no parsing
HTML or hiding duplicates after issuing proofs.

Acceptance: new PostgreSQL mixed-selection cases for 10/0, 20/3, and 30/7;
a real HTTP scenario with 100 eligible books and active placements tests a
saved 20-slot/5-cap revision, a 10-slot/zero-cap revision and restoration on the
same router. Tests are registered in existing suites, not yet CI-confirmed.
Measure the extra policy read, p95/p99, fill rates and timeout behavior under
all flags. No new migration in F4, no production opt-in, no VPS deployment.
