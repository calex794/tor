# DROP-U2f12: competing executor pools (test only)

Prepare five real one-chapter bound SINGLE occurrences on disposable
PG/MinIO, using the existing authenticated settings/publication services.
Use two independently connected PgCatalog pools and the production
four-claim batch executor. After controlled expiry of the fixture's initial
claims, A claims the oldest occurrence and pauses after a verified provider
read, before its tariff CAS. While A is paused with a live lease and no
receipt or debit, B must commit all four other occurrences, in due order.
Assert that A remains unchanged and cannot be claimed by B. Release A;
it commits exactly once and observes no remaining due claim.

Require exactly five successful reads, five original editions, five exact
receipts, zero remaining cap, one additional claim epoch per book and
no new claims/provider reads on the final idle call. The rendezvous has
a 60-second timeout, below the 120-second lease. Emit elapsed wall time
for this controlled witness, not a production throughput measurement.
Mandatory DROP_U_TARIFF_SCHEDULED_EXECUTOR_REPLICAS_OK and negative marker
gate. Test-only increment, no production source change or new dependency.

This proves actual overlapping executor work through separate database
pools in one test process. It is not a two-server binary or multi-host
deployment test, a proof of long-term scheduling fairness, an outage
recovery test, or a mixed-reader resource benchmark. Those gates and
full combined CI remain necessary before activation.
