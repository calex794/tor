# AVAIL — VPS runtime override admission

AVAIL-01 through AVAIL-03f are in main at 197290e6. The release guard must
recognize the exact compatible boolean names, rather than refuse a release
when an operator intentionally stops one of these product capabilities:

- TOR_RECOMMENDATIONS_ENABLED
- TOR_EDITORIAL_PROMOTION_ENABLED
- TOR_LAYER_PAGES_ENABLED
- TOR_S020_ACCESS_EDITOR_ENABLED
- TOR_MOD_OVERDUE_OBSERVER_ENABLED
- TOR_COVER_WORKER_ENABLED
- TOR_CHAPTER_IMPORT_WORKER_ENABLED
- TOR_SCHEDULED_RELEASE_WORKER_ENABLED
- TOR_GUEST_PREFIX_WORKER_ENABLED

Absent settings use the application defaults; explicit 0 stops and explicit
1 retains existing runtime checks. Only 0/1 are accepted by the release guard.
No settings are written or removed, and no new provider, checkout, paid
publication, reader-mode, storage authority or mail activation is admitted.
The existing guard checks file ownership, syntax, duplicates and the other
established provider prerequisites; it is not evidence that a worker started
or that its live schema and remote storage are reachable.

Read-only rollout checklist on the actual VPS:

1. Run the exact staged release script with --check-runtime as root; expect
   TOR_RUNTIME_ENV_OK. Do not copy secret environment files into reports.
2. Review only the nine allowlisted boolean assignments in tor-app.env and
   tor-runtime.env. Leave intentional emergency stops intact; absence is
   preferred for automatic operation. Do not rewrite credentials or remove
   flags automatically.
3. After the separately authorized exact-main deployment, verify /readyz and
   the protected /ops/overview. Worker startup evidence and queue outcomes
   must be checked separately. For a stopped or unready worker, identify the
   actual dependency before modifying configuration.
4. Verify owner cover/import/schedule and guest preview journeys with safe
   fixtures. Do not consume retained production jobs solely to prove health.

This follow-up only aligns configuration admission and adds synthetic
guard tests. No VPS access or deployment is claimed.
