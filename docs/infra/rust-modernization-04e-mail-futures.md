# RUST-MODERN-04E: all-features mail test futures

Tracking #1655; cumulative verification #1659.
Baseline: combined audit 48305675732, exact audited merge
38dd22689bd6e0c2de37c153ee664aad71cb6621, artifact 16287695485.
All 4 jobs passed. Edition compatibility and future_not_send zero in
all three profiles. Production large_futures 14 -> 0; Default 8 -> 0;
All-features 37 -> 23. Significant-drop rows 40 -> 38 (Production
and All-features), 35 -> 33 (Default). Coordinate comparison confirms
the two selected guards disappeared and the only other coordinate
movement was +5 lines in the same worker contention file.

All 23 remaining large_futures are in test code, including test-only
loopback acceptance modules under src/. No production dispatch
implementation change is needed.

## Direct sites: 12

Coordinates refer to the audited merge snapshot.

| Path under crates/ | Lines | Count |
| --- | --- | ---: |
| mail/tests/quota_pg/support_dispatch/worker.rs | 123, 131, 133, 134, 136 | 5 |
| mail/tests/quota_pg/support_dispatch/worker/recovery.rs | 101, 140, 170 | 3 |
| web/src/auth/reset_queue/dispatch/registration_acceptance.rs | 73, 76 | 2 |
| web/src/auth/reset_queue/dispatch/support_acceptance.rs | 139, 142 | 2 |

Box inner worker futures, joined scope or selected scope at the
diagnostic sites; retain task-local loopback routing, inline polling,
same join/select ordering and cancellation, and all assertions.
Do not spawn a task or move SMTP outside its fixture scope.
Each direct boxing allocation is test-only. No speed claim.

## Parent sites: 11, defer pending audit

| Path under crates/ | Lines | Count |
| --- | --- | ---: |
| mail/tests/quota_pg/postbox_profile.rs | 158, 454, 466 | 3 |
| mail/tests/quota_pg/support_dispatch/worker.rs | 78 | 1 |
| web/src/flow_runtime/mail/tests/activation_http.rs | 417 | 1 |
| web/src/flow_runtime/mail/tests/activation_http/positive.rs | 162, 328, 335 | 3 |
| web/src/flow_runtime/mail/tests/activation_http/resend.rs | 60, 61, 121 | 3 |

Same leaf-first approach as 04B: avoid boxing any parent whose state
will already shrink with the direct changes. Reaudit all profiles,
inspect any residual coordinates and run actual mail-loopback
regressions. Keep 38 reviewed significant-drop rows visible;
no blanket suppressions. The edition switch is separate.
