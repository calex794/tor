# DROP-U2f9: planner-scale and overlapping replica sweeps (test only)

Real disposable PG18 foundation suite: 1,025 configured books (513 eligible
inherited/override, 512 Off) and 4,096 unconfigured draft books. Bulk SQL
seeds only fixture books/settings; production per-book transactions and
authorization/cap/slot preparation are used for every page. Hold three
eligible Book rows across the first sweep, including the final one; require
all other eligible rows to be prepared and all 33 pages to match the
configured keyset, with the last one-row tail resetting the cursor.

Release the locks, restart from the same boundary with two overlapping
sweeps, require their union to cover every eligible book, compare all
replayed exact occurrences and prove no duplicate slots, refilled caps,
claimed leases, chapters or tariff receipts. Retire only these disposable
settings/slots after assertions, preserving history. Report total scan time
and per-page p50/p95/max; bound every page by the existing 45s budget.

The 15s runtime pause is not included in these measurements. Even zero-cost
pages require 33 cycles for this fixture (8m15s of configured sleep); at most
one due occurrence is claimed per cycle. The test measures discovery and
planning contention, not replica claim fairness, complete HTTP load, VPS
capacity, or production activation. No runtime changes, schema or dependencies.
