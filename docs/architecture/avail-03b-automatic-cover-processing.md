# AVAIL-03b — automatic private cover processing

The existing verified-source image worker no longer needs a separate opt-in in the authenticated PostgreSQL application when the private S3 adapter is configured.

| Setting | Runtime | Schema | Outcome |
| --- | --- | --- | --- |
| absent | authenticated PG + configured private S3 | ready | run and enable existing owner upload route |
| absent | authenticated PG + configured private S3 | unavailable | skip with warning; no worker-dependent owner upload; restart after remediation |
| absent | demo / AUTH=0 / no configured private S3 | n/a | do not start |
| 0 | any | n/a | stop; existing cover reads remain independent |
| 1 | non-demo PG + configured private S3 | ready | run, including legacy explicit reader-only worker configuration |
| 1 | missing dependency or unavailable schema | n/a | reject startup |
| malformed | any | n/a | reject startup |

The read-only readiness checks use the existing bounded database pool. Check queue/source/variant columns, moderation request and decision schema, and the active database approval trigger before selecting the worker and its existing upload route. No DDL, bucket creation, new credential scope, public publishing, CDN lifecycle, GC, or other worker changes. S3 adapter configuration is not proof of provider access; existing bounded GET, digest, PUT and verification checks still govern each job. Old durable jobs use their stamped recipe and lease; the existing retry/quarantine limits remain unchanged. Production requires working private S3 credentials; live provider health is not claimed.

The actual shared PostgreSQL/MinIO/Chromium owner-cover acceptance now removes the opt-in from its environment, checks the worker startup evidence, and retains the real upload, moderation and anonymous-access assertions. The exact production-profile smoke explicitly keeps the stop at 0 and checks it is honored. Added a 16-combination runtime-selection matrix and schema-outcome tests. No production changes. Require exact-head acceptance before merge; stacked on AVAIL-03a.
