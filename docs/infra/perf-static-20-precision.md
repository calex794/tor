# PERF-STATIC-20 — classify Cargo-perf name collisions

ALG-00 #1244, PERF-01 #882, existing independent PERF-STATIC. Base 346ed14154a20bd5145c84f39d308f2a382a9bb9.
No production code, SQL, toolchain, dependency, runner permissions or deployment
change.

Pinned upstream Cargo-perf v0.6.0 (binary 0.5.6), source commit
0c70a2ef086840f2b96a3991710e8cdfd73ddfbb, async_rules.rs:
the blocking rule matches final function names, not receiver types or module
paths. It reports SQLx bind and arbitrary status/spawn as blocking std calls.
In the earlier archived audit 1,556 of 2,350 warnings were this rule. That
is not evidence that every one is a false positive.

Use the existing pinned offline ast-grep to capture explicit SQLx constructors
and immediate receivers of bind calls. Join exact nested byte spans, not
line text or method names. Convert raw proc_macro2 columns to byte offsets.
Only direct qualified constructor/bind chains qualify for sqlx_builder_bind.
Use existing structural std candidates and explicit test scopes; classify
the rest as unresolved_async or other_candidate. The labels are syntax-only;
even a qualified path can be shadowed. Preserve raw severity, count and index.
Unknown receiver types, macro/alias limitations, invalid offsets and other
methods are not suppressed; they require later typed analysis. The old
structural delta reports are unchanged. No fixes or baseline suppression.

Controls use the same raw and AST tools, checked-in immutable source, with
two chained binds, generic constructor, explicit std sleep, unknown bind,
blocking command status, response status, Tokio spawn, and post-fetch bind.
Check exact annotated classification, complete file/rule coverage, source
manifest and evidence spans. Regression tests cover Unicode offsets, mixed
same-line calls, unsupported receivers, stale evidence and raw accounting.
Output precision-findings.json and precision-summary.json in existing
artifact; raw tor.stdout remains unchanged. Actual CI counts must be recorded
before claiming improved precision.

## Control correction

The first real CI control failed on its second chained bind because a
line comment lies between the captured receiver's end and the dot.
The classifier now skips only whitespace and Rust comments (including
nested block comments) in the receiver-to-method suffix. It still requires
an exact AST receiver chain, literal dot, bind token and opening parenthesis.
No alias, intervening method, malformed comment or comment text qualifies.
The original immutable analyzer control is unchanged. The retained failed
run 53215656358 / artifact 18432477459 was replayed against the verified
control-source SHA: all five raw bind locations classify as expected (three
builder binds, two unresolved). Additional trivia/rejection controls passed
in local Python. Full repository workflow rerun is still required.
