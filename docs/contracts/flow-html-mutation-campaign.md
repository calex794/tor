# FLOW-QUALITY-05D — HTML materialization, counters and coverage mutations

Depends on the accepted-or-pending exact HTML oracle from #1851 and the shared mutation harness from #1860/#1865. This branch preserves all four #1851 test files and adds explicit independent mismatch markers. No runtime source, migrations or live system changes.

Three new isolated campaigns, ten mutants: four materialization defects (observation time, receipt replay after legacy tombstone expiry, doubled counts, hidden discards), two report dimension swaps that preserve totals, and four interval/loss defects (one-millisecond short proof, unresolved overlapping worker, hidden known losses, incorrect intersection of error flags). The six-job matrix uses a distinct disposable PostgreSQL instance per campaign. No compile errors, setup panics or arbitrary assertions count as a kill. Both baseline runs must pass.

The planned matrix is now 34 mutants: 10 reading + 8 exposure counters + 6 exposure coverage + 4 HTML materialization + 2 HTML report + 4 HTML coverage. The increase from the provisional 28 is deliberate to test storage and report errors separately. Only the previously completed reading campaign has verified results at branch creation. Exact-head and combined main integration acceptance remain mandatory.
