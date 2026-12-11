# Rust modernization — risk-based exit and operational handoff

## Decision

The owner approved ending the repository-wide lint cleanup. Accept
the accumulated changes, investigate real defects, and move to
security, fuzzing, reliability, measured performance and architecture.
No zero-pedantic-warning target, blanket lint allowances or
cosmetic splitting. Warning count alone is not a release gate.

#1733 is merged, all four workflows passed. #1735 includes #1734;
accept only the cumulative candidate. Historical Production artifact
16417526912, audit 48569248878: COMPLETE_ADVISORY, cargo exit 0,
21 members, 301 targets; 6194 unique warnings, including other 4947,
syntax/API 727, numeric 413, memory/work 69, resource lifetime 38.
Other declined 5006 -> 4947: 59 net removals, including all 45
planned 08C removals. This is measured compiler evidence, not
functional acceptance, and not a measurement of current main.

## Acceptance and synchronization

#1734 Integration 48567851695 succeeded; REC 48567851556 failed
at editorial_pg.rs:611 on the second live_cards read after releasing
admin_hold. Job 149227439205 PG log confirms statement timeout on
the editorial selection SQL. Two parallel workers subsequently could
not map dynamic shared memory; root cause remains unproven. Neither
query nor fixture was changed by #1734. Record evidence on existing
[#886](https://github.com/calex794/tor/issues/886#issuecomment-7604492414).
Keep statement_timeout=750ms, lock_timeout=75ms and all assertions,
ACL, deduplication and priority. Do not mask the failure.

#1735 audit 4/4, rules and PERF-STATIC passed; Integration preflight
48569248998 and REC 48569248811 failed on the identical single
rustfmt hunk in storage_reconciliation_pg.rs. Apply exactly that
hunk. Preserve the 37 changed paths, overlay onto accepted main
598c1830882d6e7adb77e3d26f8470666c333a20, with both commit parents.
All 23 intervening paths are disjoint, including fuzz and security
changes, Cargo.lock, and updated catalog pagination.
No other production Rust changes in this exit checkpoint.
Require all five applicable workflows on the exact combined tree
before merge; verify post-merge gates and new compiler counts.
No deployment. Do not claim acceptance while CI is pending.

## Complete residual lint-code disposition

Production artifact 16417526912 contains the following 4947 other
diagnostics (derived from diagnostics.json excluding the review
queue's targeted lint codes). Assign each code to a workstream.
This is category-level triage, not proof that all locations are safe.
Keep existing advisory policy and earlier individual evidence.

| Workstream | Count | Action |
| --- | ---: | --- |
| Documentation | 2044 | Actual error/panic contracts when touching public APIs; no boilerplate sweep |
| Return contracts | 647 | Review consequential checks and ignored decisions during security work |
| Architecture | 748 | Prioritize coupling, complexity, change frequency, testability and startup flags |
| Visibility/imports | 551 | Retain boundaries unless a real ownership change is needed |
| Semantic branches | 28 | Screened; preserve explicit guards, validate behavior in security/regression tests |
| Assertion style | 264 | Keep witnesses; no cosmetic rewrite quota |
| Previously triaged small groups | 78 | Preserve documented intentional contracts; revisit if changed |
| Other style/idiom groups | 587 | Defer stylistic fixes, investigate actual defects during domain work |
| Total | 4947 | Historical snapshot, not release blocker count |

Exact code breakdown (counts, not blanket exemptions):
- Documentation: missing_errors_doc 1481, missing_panics_doc 12,
  doc_markdown 410, too_long_first_doc_paragraph 141.
- Return contracts: must_use_candidate 647.
- Architecture: too_many_lines 731, fn_params_excessive_bools 10,
  struct_excessive_bools 7.
- Visibility: redundant_pub_crate 452, wildcard_imports 88,
  enum_glob_use 11.
- Semantic branches: nonminimal_bool 8, match_same_arms 14,
  match_wildcard_for_single_variants 6.
- Assertions: assert_is_empty 246, manual_assert_eq 18.
- Previously triaged groups: case_sensitive_file_extension_comparisons 20,
  comparison_chain 3, default_trait_access 3, duration_suboptimal_units 13,
  empty_enums 1, explicit_iter_loop 1, float_cmp 2,
  inconsistent_struct_constructor 2, literal_string_with_formatting_args 5,
  manual_assert 1, match_wild_err_arm 1, needless_pass_by_ref_mut 2,
  option_option 2, range_plus_one 1, ref_option 1,
  suspicious_operation_groupings 7, trivially_copy_pass_by_ref 1,
  unnecessary_trailing_comma 3, unnecessary_wraps 2,
  unused_async 5, unused_self 3, verbose_bit_mask 1.
- Other style: unnested_or_patterns 18, unreadable_literal 187,
  many_single_char_names 26, needless_raw_string_hashes 64,
  items_after_statements 92, use_self 7, ignored_unit_patterns 19,
  semicolon_if_nothing_returned 5, useless_let_if_seq 10,
  similar_names 43, single_match_else 27, cast_lossless 25,
  unnecessary_semicolon 8, uninlined_format_args 27,
  tuple_array_conversions 9, if_not_else 7, struct_field_names 5,
  manual_string_new 8.
Earlier individual review counts are historical; do not infer
coordinate-by-coordinate equivalence from category counts.

## Targeted semantic screening

Read 45 primary spans across nonminimal_bool, match_same_arms,
match_wildcard_for_single_variants, fn_params_excessive_bools and
struct_excessive_bools, with surrounding source for sensitive
decisions. No additional mechanical rewrite selected.
- Preserve hidden preference clear-after-revocation behavior,
  ZIP/DOCX path traversal guards and saved-free pin removal fence.
  Traffic thresholds, room pagination, denied import cancellation
  and visual opt-in remain explicit.
- Equal branches: immediate/low-confidence SmartTime timing,
  explicitly forbidden image metadata, separate mail proof modes,
  finance 409 mappings, planner outcomes, admin heading and job
  finalization test outcomes do not justify merging policy branches.
- Wildcards: IP quota key retains V4, handles mapped V6; five test
  wildcards panic on unexpected variants. Preserve negative witnesses.
- Ten boolean-parameter sites cover import/PACK workers, cover/CDN,
  guest-prefix, paid bootstrap and moderation. Review truth tables
  and call-site argument wiring in security work. Explicit reader-only
  cover worker mode differs deliberately from automatic selection.
  Seven structs hold independent evidence/configuration flags;
  do not force mutually exclusive states without domain evidence.

## Next priorities and exit criteria

1. Accept this checkpoint only after full CI. Do not separately
   accept #1734. #1700 declares a compiler support floor and is
   an independent policy decision; historic dependency security
   check failed, leave unmerged pending deliberate review.
2. Continue existing fuzz work #1739/#1743/#1744. HTTP campaigns
   #1732/#1736/#1737/#1738 are already accepted, do not duplicate.
   Focus on auth/ACL, paid grants, exact versions and price,
   idempotency, archive/reader bounds, startup readiness matrices.
   Review consequential must_use candidates by actual callers:
   contracts/access.rs can_manage, can_transfer_owner, permits_current;
   contracts/flow.rs accepts; contracts/reader_manifest.rs valid_place
   and is_completed_place; accounts/services/security.rs verify_password
   and verify_password_for_step_up; commerce/services/entitlements.rs
   decide_direct_purchase; storage/domain/provider.rs bucket/size checks;
   storage/services/crypto.rs verify_ciphertext. The lint is not
   evidence that any caller presently ignores an authorization decision.
3. Reliability: reproduce #886 on disposable PG18, repeat the
   128-duplicate scenario with representative catalog size, measure
   plans/BUFFERS, p95/p99, timeout rate and worker/lock evidence.
   No relaxed production timeouts or assertions. Verify restore and
   interruption recovery (existing #739). Optimize only measured
   bottlenecks; historical HTTP comparison is not an SLA or proof
   of broad speedup.
4. Architecture: combine actual complexity, coupling, failure risk
   and testability; preserve existing file and fan-out constraints.
   Do not automatically split the 731 length candidates.
5. On future changes, investigate new correctness/security violations
   and unexplained warnings, comparing exact per-profile diagnostics
   rather than line-shift counts. Documentation/style are opportunistic.

Mass cleanup stops now. Accumulated functional acceptance, fresh
audit and post-merge verification remain mandatory before declaring
this checkpoint complete. No production deployment.

## Final candidate evidence and integration of accepted fuzzing

Exact #1735 head f14c2133432a93f10f353df57d517bb1c5f2161a
tested merge 5a4cb1403ea1a482f43ce649a90528b4d37e4e39, tree
0ba2accd12fda92b07e633f1e3aaac3869cb3743. All five workflows
SUCCESS: Integration 48676638593 (25/25), audit 48676638519 (4/4),
REC 48676638648, rules 48676638550, PERF-STATIC 48676638511.
The earlier editorial test passed without changes to its query,
timeouts or assertions. This does not resolve the intermittent
timeout root cause; #886 remains the diagnostic follow-up.

Production artifact 16470745940: COMPLETE_ADVISORY, cargo exit 0,
21 workspace members, 302 reported targets, 6206 unique warnings.
Memory/work 75, numeric 413, syntax/API 728, resource lifetime 38,
other 4952, Edition 2024 zero. Compare raw primary spans from
artifact 16417526912 (6194 warnings) using a multiset of lint code,
path and trimmed source text, ignoring shifted line numbers.
Exactly 12 new sites, no removed signatures:
- catalog_pagination_http_pg/fuzz.rs: too_many_lines 191,
  assert_is_empty 373;
- paid_grants_s3_pg/grant_fuzz.rs: doc_markdown 1,
  option_if_let_else 26, assigning_clones 78 and 89;
- s020_age_checkout_http_pg/fuzz.rs: doc_markdown 2,
  assigning_clones 81,91,96,107, assert_is_empty 313.
All are in newly added integration fuzz fixtures, not production
runtime changes. Defer these advisory style/test-work diagnostics
under the approved exit policy; do not suppress them or count
them as evidence of actual bugs.

Main advanced to d30ecc6f1c0b04f3028d980ab8f289166312065a
through accepted FUZZ-03A #1739 and FUZZ-04A #1744. Compare
against prior base 598c1830: 16 changed paths, no intersection
with the 38 candidate paths. Preserve the accepted fuzz workspace,
workflow, architecture witnesses and methodology. Reconcile
both parents, with no new Rust edits. All fresh exact-head gates
and post-merge checks remain required. No deployment.
