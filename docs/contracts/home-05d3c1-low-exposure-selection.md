# HOME-05D3C1: confirmed low-exposure candidate scope and relevance

FLOW computes one refresh-only organic 24-hour snapshot under the same settled
UTC boundary, registered-worker health, coverage and sample qualification as
HOME-05D1. Return no candidates if health is incomplete. Aggregate only actual
home organic observations, filter to materializable basic books, and rotate a
bounded pool of at most 512 qualified low-exposure books by closed-hour hash.
Unknown, insufficient evidence and >=5 observed views are not low exposure.
A full-period aggregation can still be expensive; the existing 750ms
statement/75ms lock/950ms total limits apply. No request-path global scan.
Rotation is deterministic within one closed hour, not a guarantee of reach.

REC resolves a live actor's existing explicit/ranked/bookmark interest weights.
Only positive scores are eligible; unknown interests yield an empty shelf.
Reapply live session, public/basic/general, Hide, theme and owner exclusions,
and free current publication to the bounded pool. Reject invalid or duplicate
scope IDs; ignore unhealthy, stale (>120s) or old-window snapshots. Sort by
existing weighted score before taking 12; ties preserve shared rotation.
Never use campaign priority, new behavior tracking or a claimed quality score.

The shared scope and personalized card projection are internal; neither
grants reading rights or stores private profiles. The 150ms selection budget
includes interest lookup and live card hydration. On any failure omit the
optional shelf. Add no migration or feature dependency. Separate application
cache and SSR integration remain to be done, including deduplication policy
in HOME-05E and exact-head PostgreSQL/browser/load acceptance.
