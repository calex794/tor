# GLOBAL-04B — existing real PostgreSQL browser scenarios

Prepared on GLOBAL-04/05/06 consolidated head 7547514ce508ce8f21f970a6c579563678cdc011 without
changing that branch or triggering another coverage run.

Historical baseline a2ab0401d0638d9cb537e9d612550138a813a0d0:
both successful browser artifact reports contain 32 matching tracked
asset identities. Union by canonical UTF-16 ranges: 18 observed,
14 unobserved, 86,302 executed of 167,579 observed source units
(51.50%); all asset source units total 245,536. Do not label
unobserved files as measured zero coverage.

Add explicit start/stop to existing BR-060 archive, author chapter and
editorial PostgreSQL Chromium scenarios. Existing CI already runs all
three under the reader-browser coverage gate. Do not add a job, runner,
test duplicate, timing relaxation or production modification. Preserve
the editorial no-JavaScript page as an uninstrumented control. Stop
pages before successful context closure; the existing failure cleanup
remains intact. Architecture tests check explicit page lifecycle and
both existing workflow entrypoints.

Expected new evidence includes archive/layer readers and TOC, author
book creation/settings and public/private editorial observation assets.
These are hypotheses, not execution claims. Re-measure exact-source
ranges and report unresolved files before targeting additional suites.
Historical SQL and Rust data come from other checkouts and must not
be merged into this browser baseline. Runtime validation pending.
