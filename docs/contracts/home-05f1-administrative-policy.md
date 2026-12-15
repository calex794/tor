# HOME-05F1 — versioned administration: policy contract

The first slice introduces a validated typed policy and makes the mixed
showcase allocator consume it. The live repository still uses the default;
no settings are persisted or exposed to administrators by this slice.

| Field | Default | Accepted values |
|---|---:|---|
| Total showcase slots | 40 | 10–40 |
| Editorial cap | 10 | 0–10, not above ceil(slots/2) |
| Personalization share of feasible draws | 80% | 0–100%, step 5 |
| Requested soft owner ceiling | 30% | 10–100%, step 5 |
| Reserved organic places in a full row | 30 | 0–slots, editorial cap <= slots minus reserve |
| Paid positions | 0 | Always 0 |
| Owner gap | 2 | Fixed in this slice |
| Rotation | 5 minutes | Unchanged |

The earlier administration roadmap contemplated a cap of 20 promotions.
That is not enabled: HOME-05E1 establishes the current hard cap of 10.
Do not raise it without a separate approved policy change and acceptance.

Personalization distributes ceil(k * percent / 100) preferred draws
across a prefix of k positions, with hard source/owner feasibility checked
first. At 80% it exactly preserves four preferred draws then one open
draw. These are draw preferences, not guaranteed final relevance ratios.
The hard cap never relaxes for sparse inventories. An organic shortage
can shorten the row; the reserve is a full-row target, not a guarantee of
inventory. The owner ceiling remains soft as previously specified.

Tests cover invalid cross-field combinations, all configured slot/cap/reserve
combinations in representative inventories, the personalization schedule,
and actual allocator behavior for short and full inventories. Separately,
an equivalent arithmetic model checked 5,741,376 valid slot/cap/reserve and
inventory combinations and 61 personalization checks with zero violations.
This does not replace Rust/PG/browser acceptance.

Next slices:
- F2: immutable revision snapshots, atomic optimistic compare-and-set,
  administrator session/role authorization at write time, audit receipt,
  rollback as a new revision. Bind current revision to one request.
- F3: native admin form, current revision, explicit ranges, validation,
  conflict feedback, history/rollback, CSRF, no-store. Reuse admin shell.
- F4: repository wiring without rebuild/deploy; bounded settings read,
  invalid/unavailable policy fails safely; rotation/pacing settings require
  an explicit contract. Verify current configuration matches previous
  default and no paid path is enabled.

No schema migration, user-specific analytics, paid activation, flag change
or deployment in F1.
