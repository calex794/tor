# TOR CI: two modes, one required acceptance gate

Ordinary draft PRs run Repository rules, the existing conservative selector and a quick preflight: formatting, file/module boundaries, RIL/security/UI inventory parity, cached workspace/all-targets compilation, combined S3 feature compilation and non-ignored library tests. Prose-only diffs skip Cargo. Full integration suites do not start on an ordinary draft.

Marking a PR ready for review automatically requests every existing integration suite. The same preflight is required before any expensive job. A successful quick run does not satisfy ci-required: the intentionally blocked final check is not a defect or merge approval. Converting back to draft or pushing a new revision supersedes the earlier PR run. Main and manual acceptance remain full; the existing 100k import proof on main and explicit 100k branches is unchanged. Ordinary PR import workload remains 25k as before. Explicit benchmark/coverage/diagnostic draft branches retain their existing full workflow behavior.

PostgreSQL and browser acceptance, including historical schema fixtures, remain in full CI and the existing manual suite workflows; there is no new reduced PostgreSQL proof. Use a manual specialist run when debugging a specific suite. No existing test commands, matrix axes, release receipts, main protection or deployment workflows are removed or changed.

Acceptance: demonstrate quick draft with no expensive suites; demonstrate ready event at the same head and full acceptance; verify the quick result cannot satisfy the required merge check; record actual wall time and runner minutes before claiming savings.
