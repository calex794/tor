# TOR branch hygiene (I-07/I-08)

GitHub automatically deletes new merged heads. This workflow removes older
exceptions without treating inactivity or a closed unmerged PR as evidence.

- Automatic prune: trusted main push changing hygiene files, then every Monday
  at 04:23 UTC (07:23 MSK). Manual dispatch defaults to read-only audit.
- Candidate: same-repo closed PR merged directly into main, exact current head
  SHA, and the recorded merge commit proven reachable from fetched main.
- Keep default, protected, reserved release/upstream and all open PR heads and
  bases. Intermediate merges, closed unmerged, changed and unmatched refs
  require separate review.
- A fresh open-PR and protected-branch inventory precedes each batch of 50.
  Git exact leases and atomic pushes prevent deleting a moved ref. The API
  inventory cannot be transactionally locked against a newly opened PR;
  branch protection and rechecking just before the push minimize that window.
- Up to 2,000 candidates per run. A rejected atomic batch stops the run, without
  unconditional retries. Next run reconstructs the plan from GitHub.
- JSON artifact records candidate SHA/PR/merge proof, held reasons, skipped
  branches, confirmed pushes and errors. Retention: 30 days.
- No deployment, production access, workflow-run cancellation, or Git history
  rewrite. Only the trusted main workflow can run prune.

Donors: [Akula](https://github.com/Lalalalendia/Akula/blob/main/.github/scripts/branch-hygiene.cjs),
[NOQ](https://github.com/calex794/noq/blob/main/.github/workflows/branch-hygiene.yml),
[RAR2](https://github.com/Lalalalendia/rar2/blob/main/.github/workflows/branch-gc.yml).
Tests cover classification, fork and stacked PR protection, fresh state, trust
boundary and a real local bare Git repository's atomic compare-and-delete.
