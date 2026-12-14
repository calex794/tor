# HOME-PERF / MATRAS-01–03: persistent rank directory

Evidence-only child of #1871. Never merge diagnostic files into main. #1869 has shared immutable 256-entry leaves but clones the entire flat leaf directory and recomputes prefix starts after changes. #1871 reduces tier duplication but retains the directory limitation. #1873 tests the journal bridge; #1877 addresses publication locking separately. Do not disturb those branches.

## Research and transfer

- https://github.com/tarantool/small/blob/master/small/matras.c
- https://github.com/tarantool/small/blob/master/small/matras.h
- https://github.com/tarantool/tarantool/blob/master/src/lib/salad/bps_tree.h
- https://www.tarantool.io/en/dev/core/allocators/
- Notion research: Operational Hot View (3dd32a84beec8182a369fd59387521bf), Live Index (3dd32a84beec8190b74cc15e2d19496d), Avito Smart Cache (3dd32a84beec811c966ee9dbf580b1c7).

Matras addresses fixed-size objects through a hierarchy and preserves read views with copy-on-write. Its allocation and reclamation semantics are not interchangeable with ordered-key deletion. An order-statistic directory needs ordered separators and subtree counts, in addition to shared storage. The new implementation is independent safe Rust, not a C port, with no external code copied. Binary AVL join is a deliberately small first comparison, not a Matras clone or a full BPS-tree. A higher fanout directory is a follow-up only if read and write evidence warrants it.

## Experiment

Compare the existing Blocks implementation directly with a persistent AVL directory over sorted immutable leaves of at most 256 records, using ID and descending (date, ID) keys, on 100k and 1M keys. Exact sorted-vector reference, present and absent lookup, rank and select, retained old generations, 9 delta batches of 1/64/512/1024 edits per key type, alternating five paired repetitions. Include an independent BTreeSet churn test with splits, joins, empty and rebuild. Validate AVL height, count, separator, leaf order and capacity. Report individual and deduplicated pair memory estimates, copy counts, tree height, occupancy and read/update timings. Single-update node-copy bound is a diagnostic structural gate only. No timing threshold tuned before evidence. No claim that modeled memory equals allocator bytes or RSS.

Limitations: generic directory only, not whole tiered index or HTTP; the two key shapes do not exhaust Book metadata and campaign ordering. Leaves coalesce adjacent siblings but do not enforce minimum fill. Per-edit allocations can regress batch writes. Need exact whole-selector parity, skew/churn and actual retained RSS before integration. No production query, ACL, migration, serving code, dependency, VPS or feature flag changes.
