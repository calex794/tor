# GLOBAL-08E — complete evidence set for the #1756 integration checkout

On 30 December 2026 the strict join succeeded for checkout
`a9e7f2179ef316ee6dd37cf2b7d8e21198d7296d`, the GitHub test merge of
`845052c643e35bbf8f9e106fe849b44d79cd64ba` into
`c5723020b4ad3ae1a3b8d232ad40e809d3df7cf4`. This measurement predates
#2117. Recompute it for later commits without mixing artifacts.

All 13 test profiles, the 19 targets in this checkout's manifest, both
Chromium reports and the SQL/infrastructure report passed validation.
The join returned `evidence_complete=true` with no missing profiles.

| Rust sources | Executed lines | Mapped lines | Coverage |
| --- | ---: | ---: | ---: |
| Ordinary default and S3 | 69,473 | 194,208 | 35.772% |
| Eleven runtime profiles | 136,081 | 185,974 | 73.172% |
| All thirteen test profiles | 178,255 | 195,360 | 91.244% |
| All tests plus libFuzzer | 178,309 | 195,360 | 91.272% |

The union counts a tracked path and line only once. Fuzzing reached 54
additional lines already mapped by tests, including 19 in books, 17 in
ingest and 10 in commerce. Coverage includes test code inside Rust source
files. Of 1,455 source files, 1,361 recorded hits, 11 were mapped with
zero hits and 83 were unmapped. Percentages exclude unmapped files.
Function, branch and region metrics remain separate per build.

## Where to add tests

17,051 mapped lines remained unexecuted. Holding the denominator fixed,
7,283 extra line hits would bring the union to 95%. Check unmapped sources
separately before treating this as a production target.

| Crate | Uncovered mapped lines |
| --- | ---: |
| web | 10,224 |
| books | 1,920 |
| commerce | 1,312 |
| recommendations | 569 |
| reading | 467 |
| All others | 2,559 |

The first five web gaps under `crates/web/src/` were `auth_startup.rs`
(199), `drop_pack_bootstrap.rs` (190), `auth/package_covers.rs` (187),
`auth/author_price_defaults.rs` (159) and
`homepage_updates/optional_shelves.rs` (155). Prioritize missing behavior
checks over increasing run duration merely to raise the line count.

## Other evidence

Chromium observed 18 of 34 tracked scripts. The two profiles together
executed 113,664 of 222,631 observed UTF-16 units (51.055%). The other
16 scripts had no exact execution observation. All 360 migrations applied
on both fresh and upgraded PostgreSQL. Of 1,264 SQL/infrastructure paths,
610 had syntax checks and 294 remained unmeasured beyond the migrations.
The migration results do not measure branch or trigger execution.

## Reproduce while artifacts are available

Use a clean detached checkout of the full test merge SHA above. Download
the original artifacts from the following successful runs. Keep each
browser and SQL report in its own directory.

- [Ordinary tests](https://github.com/calex794/tor/actions/runs/52691399716) — 18214949799, 18216413005.
- [Integration](https://github.com/calex794/tor/actions/runs/52691399920) — runtime profiles
  18217880077, 18217715273, 18217606310, 18217414911, 18217203309,
  18217039018, 18216912464, 18216757093, 18216623726, 18216523679,
  18216113623. Browser visual 18215779633, reader 18217611387, SQL
  18214964988.
- [Fuzz coverage](https://github.com/calex794/tor/actions/runs/52691399732) — 18218165469.
  Use the root report and original LCOV files. Exclude the minimized copy.

Place the 13 individual test JSONs in `$EVIDENCE/tests` and use the
following command from the checkout root with a fresh output path.

```bash
args=()
for file in "$EVIDENCE"/tests/*.json; do
  args+=(--test-report "$file")
done
python3 tools/global_coverage_join.py "${args[@]}" \
  --fuzz-report "$EVIDENCE/fuzz" \
  --browser-visual "$EVIDENCE/visual/report.json" \
  --browser-reader "$EVIDENCE/reader/report.json" \
  --sql-report "$EVIDENCE/sql/report.json" \
  --output "$EVIDENCE/coverage.json"
```
