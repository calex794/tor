# AVAIL-03a — internal moderation observation

The existing bounded MOD overdue ledger reconciler is automatic in authenticated PostgreSQL only. No new query or persistence mechanism is introduced.

| Setting | Runtime | Ledger probe | Outcome |
| --- | --- | --- | --- |
| absent | authenticated PG | ready | run after listener bind |
| absent | authenticated PG | unavailable | skip with warning; restart after remediation |
| absent | demo / AUTH=0 | n/a | do not run |
| 0 | any | n/a | do not run |
| 1 | authenticated PG | ready | run |
| 1 | missing dependency / unavailable ledger | n/a | fail startup |
| malformed | any | n/a | fail startup |

Explicit bell delivery still requires its own approved recipient and threshold policy, authenticated PostgreSQL and a working observation ledger; auto mode cannot downgrade an explicitly requested dependent worker. No email, push, paid operations, schema mutations, new pool, S3 cutover or production configuration changes. The observer retains existing transaction serialization and bounded batches; existing PG/HTTP deduplication and authorization tests remain intact. Added pure configuration and readiness matrix tests and an actual ledger readiness probe in the PG fixture.

S058 scheduled publication (including verified paid editions), cover and chapter import workers, CDN, storage migration and external delivery are deliberately outside this slice. Each requires its own readiness and operation audit before changing its default. CI and live process acceptance are required before merge; this document is not a production activation claim.
