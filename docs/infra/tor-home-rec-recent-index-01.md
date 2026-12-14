# HOME-PERF-17 — REC catalogue recent-order index

Source: isolated #1813 commit b9a68a9003a85dee34233522871d182854010a6e,
run 49137507703, job 151154612069. 100004 catalogue books. 17 ordered
full-row REC parity cases passed. G0i keeps the exact current SQL and
adds the partial descending created_at/id index. G1 is rejected.

| Profile / plan | G0 ms | G0i ms | G1 ms |
| --- | ---: | ---: | ---: |
| guest custom | 61.029 | 0.140 | 0.213 |
| guest generic | 64.567 | 7.671 | 403.423 |
| member custom | 66.452 | 0.223 | 0.326 |
| member generic | 66.200 | 7.761 | 398.390 |

Test index 3170304 bytes; create plus ANALYZE 1724.47ms. In two paired
reversed HTTP rounds, with M9b and R3 held constant, full pages at
25 RPS improved from 180/751 scheduled to 751/751; p95 1969–1973ms
to 26.82–28.45ms. This oracle includes 40 mixed cards, exact release
shelf and exact ten-card REC IDs/revisions for 500 members and guest.
At 100 RPS the G0i arm still had only 762/3002 full scheduled pages,
413 dropped iterations and five missing/mismatched REC panels.
No access, duplicate, release-order, HTTP status or SQL evidence
errors were reported. The whole load workflow is failed, not green.
The index's isolated benefit is established; production capacity is
not. M9b and R3/R5 remain separate unmerged work.

Promote only the proven DDL (rename the diagnostic index).
Existing REC SQL, discovery views, ACL, grants, data and preferences
unchanged. Fresh and installed upgrade smoke checks validate the
index shape and readiness. No SQL plan forcing, cache or timeout
change. The migration uses an ordinary transactional CREATE INDEX;
it blocks conflicting book writes during build. The CI build time
is not a VPS downtime estimate. Before deployment measure actual
catalogue size, disk/WAL headroom and maintenance lock budget.
If the deployment window cannot tolerate the build, plan a separate
reviewed online-index migration; do not silently ignore failures or
alter the migration after it has been applied. No live migration
or deployment as part of this PR.
