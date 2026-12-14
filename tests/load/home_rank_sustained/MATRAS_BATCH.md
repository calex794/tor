# MATRAS-06: batch-aware persistent directory

Evidence-only child of #1880. Never merge diagnostic files into main or relax workflow allowlists. Preserve #1880's exact-head results. No production query, ACL, migration, serving path, dependency, VPS or feature flag change.

## Prior evidence

#1880 specialized workflow 49341855423 passed both jobs (151839037101 and 151839037991). ID and descending date/ID exact vector comparisons and churn passed at both scales. At 1M ID, median across five single-key scenario medians: flat 27,251 ns, sequential AVL 1,814 ns. At 1M date/ID: 25,616 ns vs 1,923 ns. ID scattered 1024 batch step 4: 672,361 ns flat vs 1,810,328 ns AVL, 26,577 allocated nodes counted during edit; date/ID: 987,223 vs 2,524,200 ns, 27,170 nodes. Read triple (rank, at, get) ID 376 vs 314 ns, date/ID 566 vs 477 ns. First ID generation model bytes: 8,218,792 vs 8,500,032; retained pair 8,284,904 vs 8,502,848. AVL improves single edits but is not a memory win and regresses larger batches. Not HTTP or actual RSS.

#1871 disjoint-tier whole index reached 63,113,416 estimated bytes at 1M balanced synthetic keys; #1873 previous cumulative-block journal bridge reached 113,681,496 at 1M. Different structures/fixtures. Do not equate these with the generic directory estimates.

## Hypothesis

Share common ancestor paths across all sorted net insertions/deletions in one batch. Partition edits by original separators, reuse untouched subtree Arcs, merge each changed leaf once, and use existing AVL join for splits, emptied regions and height changes. Apply to final net key sets only: if a higher-level update repeats a key, coalesce/validate it before calling this prototype. Sorting is timed. The prototype deliberately remains binary to isolate batch sharing; wider nodes, transient mutation, arena addressing and custom allocation are separate hypotheses, not presumed improvements.

## Trial

Same runner/input, three variants (actual flat Blocks, original sequential persistent Tree, grouped persistent Tree), 100k/1M, ID/date keys; 10 successive update cases per key type: dispersed 1/8/16/32/64/512/1024, clustered 1024/64 and final single key. Five rotated repetitions per arm, 40 cases across scales, 600 timed updates. "Clustered" means consecutive source ranks; relocated keys may scatter to other leaves (especially date edits), not necessarily local in the destination index.

Check independent sorted vector, complete old and new ordering, separators, balance, rank/select/hit/miss, retained generations, pair memory deduplicated by Arc identity. Independent BTreeSet churn: 128 mixed 64-key batches, entire subtree removal, dense insert, empty batch root identity, delete to empty and rebuild; old snapshot remains valid.

Log timings, allocated-node proxies, entry-work proxies, leaf counts, heights and estimated unique bytes; entry-work proxies are not exact allocator traffic and sequential/grouped split logic counts differently. Report read triple separately. No speed threshold selected after seeing results; correctness mandatory, characterize crossover and regressions before adoption. Rust compile and test pending targeted CI. Local Rust toolchain unavailable. Full selector parity, journal bridge, real allocator/RSS telemetry, production access transitions and mixed HTTP remain separate gates.
