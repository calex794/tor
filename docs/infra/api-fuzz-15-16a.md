# FUZZ-15/16A — remaining exposed domains and reader calibration

Stacked on #1823 at cc2851913a91b0cdc7ec7d47d5fa03585679fc01. Preserve all 14 prior targets and the
unchanged 25-case mutation catalogue. Three observed survivors in run
49101667017 (bookmark-completion, bookmark-utf16-max, preview-cap)
receive interior completion checks, compact actual UTF-16 boundaries,
and independent fixed plain-text guest prefix expectations. No new
mutation cases. Extend account identity coverage to actual handle
login dispatch. Add five real libFuzzer targets: reading_progress,
recommendation_feedback, search_filters, editorial_commands and
mail_feedback. 19 targets, 172 synthetic starter inputs. Exact runtime
and source-coverage evidence pending.

The isolated lock proposal retains 303 previous package versions and
adds 35 root-lock package records, reusing six compatible newer fuzz
versions. This is not an observed Cargo resolution. A draft-only
diagnostic prints the actual lock delta if strict metadata fails; remove
the diagnostic before acceptance. No root Cargo.lock, production source,
new engine or deployment changes. No provider or production network,
real keys or real customer data.

Remaining evidence is explicit: private lexical cursor codec, private
registered chapter/asset openers, cookie/CSRF and return-target parsing,
moderation transition authority, promo candidate callers, staged source
validation, actual database policy/revision races, S3 and browser
behavior. Existing integration and deterministic tests are not falsely
credited as libFuzzer executions. FUZZ-16B must reconcile each boundary
against actual accepted evidence; add only critical missing tests and
record justified runtime-specific exclusions. Do not expand the
mutation experiment. FUZZ-17/18 then handle reproducible failure triage
and a measured regular campaign schedule.

## Resolved lock
Actual Cargo metadata on run 49452480405 produced exact patch
28b801a..460fa33. Apply all 11 hunks with line-for-line context;
338 proposed records become 335 resolved records. Remove draft-only
resolution diagnostic. Strict locked metadata/build remain mandatory.
No claim of successful execution yet.
