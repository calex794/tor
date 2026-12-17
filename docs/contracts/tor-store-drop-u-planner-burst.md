# DROP-U2f10: bounded planning burst, no production activation

The real #1930 foundation witness measured 33 planning pages in 1.885s
on isolated PostgreSQL with 1,025 settings and 4,096 unconfigured books.
The previous 15-second pause per single page imposes 495s of sleep.
Plan at most eight existing 32-setting pages serially per cycle instead
(256 settings maximum), under the SAME aggregate 45s deadline. Stop at
the end of the sweep without wrapping. Retain the last completed cursor
on a failure or deadline; partially committed preparation in an interrupted
page is replayed through the original exact idempotent DB services.

Keep the fixed 15s pause, one independently executed occurrence per cycle,
90s execution deadline, 20-chapter bound, lease and rights checks unchanged.
No new tasks, connections, concurrent page requests, dependencies or schema.
For 1,025 settings, the configured sleep floor becomes five cycles / 75s
rather than 33 / 495s. This is a calculation, not measured end-to-end speed.
No throughput improvement is claimed for the due-claim executor.

Retain the original two-book PG/MinIO cycle witness. Add 258 settings
(one real due SINGLE, 256 Off, one future SINGLE), prove the 256-row bound,
exact next cursor, real due execution even with a nonzero next cursor,
two-row continuation, no early future claim or duplicate opening and no
slots for the Off fixtures. Mandatory DROP_U_TARIFF_SCHEDULED_PLAN_BURST_OK
and missing-marker rejection. This does not measure live competing readers,
deadline cancellation or process-level replica fairness. Full combined CI
and those scale/recovery gates remain necessary before production enablement.
