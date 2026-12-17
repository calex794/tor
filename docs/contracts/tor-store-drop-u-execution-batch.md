# DROP-U2f11: bounded serial execution batch (inactive by default)

Preserve the accepted single-claim tick API and existing ordered exact
edition verification, receipt/cap transaction, 120s lease, 45s planning
budget and 15s cycle delay. The managed cycle now attempts up to four
serial claim/drain ticks under one 90s deadline and one 20-step budget.
Count failed, blocked and cancelled step attempts as work. A held frontier
does not skip chapters in that book; leave its lease intact and permit a
different due claim. Stop on no claim, technical failure or deadline.
A partial slot resumes from durable receipts after lease expiry, never
via guessed counters. The batch report preserves each tick and health
reports any failure or timeout even after earlier progress.

Real PG/MinIO: six one-chapter occurrences, oldest held, next three open,
two untouched by the four-claim limit. Provider failure stops before the
sixth claim; controlled lease expiry and release permit exact recovery.
Two additional slots with 12 and 10 chapters prove the shared 20-step
bound, active-lease exclusion and exact 2-step continuation. No duplicate
receipts, cap debit, new editions or provider writes. Mandatory
DROP_U_TARIFF_SCHEDULED_EXECUTION_BATCH_OK and negative marker gate.
The four-claim limit is provisional; theoretical sleep-only slot rate
increases from 5,760 to at most 23,040 per day, not measured throughput.
No extra concurrency, dependencies, migrations, deployed flag changes
or activation. Actual concurrent-reader load, competing executor replicas
and natural lease-expiry/failure recovery remain separate gates.
