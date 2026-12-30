# Reader oracle calibration (focused extraction from #1902)

Observed calibration run 52175154389: 22/25 curated mutants detected. Three surviving mutations: premature bookmark completion, exact 100000 UTF-16 boundary rejection, and guest prefix scalar cap reduced from 2000 to 1000. These are artificial mutants, not application defects.

Extract only the relevant reader-target corrections from #1902 onto current main, retaining the existing 14 targets and exact dependency lock. Compact descriptors generate 99999/100000/100001 UTF-16 units without exceeding the raw input limit. Check exact completion for interior, endpoint and arbitrary positions. Guest prefix assertions use independent fixed policy values and exact plain text examples across the scalar cap, including four-byte Unicode. Verify the whole percentage domain for valid projections. Eight deterministic seeds added; version only the two changed target corpus schemas.

Require fresh exact-head locked ASan smoke, replay, coverage, all 25 mutation replays, Repository rules and required Integration CI. This PR changes no production code or dependency. The broader five-target extension in #1902 still needs separate lock resolution and synchronization. Do not claim 25/25 before actual evidence.
