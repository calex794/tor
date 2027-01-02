# SUBSCRIBER-LOYALTY-01 / E-05 and subscriber pricing

Accepted requirements: [Notion register, 12 packages / 190 numbered provisions](https://app.notion.com/p/44932a84beec81fe9b77d0b73a6cd069).
Historical prototype: [#348](https://github.com/calex794/tor/pull/348), not a merge base.

## Stage 1: canonical subscription tenure

- Extend E-owned `creator_follow_periods`; preserve the existing actor-scoped routes, current active uniqueness, source validation and publication-feed interval semantics.
- Every explicit unfollow closes an active interval and opens a grace window strictly shorter than 24 elapsed hours. Retries do not extend the window. A restore creates a new physical interval with the same loyalty root and the exact sum carried from the previous interval; pauses never contribute active time.
- The latest pair/id index bounds the lookup to one history row. Existing follower-row transaction fences serialize mutations; the exact shared PostgreSQL time predicate also governs the display projection. No scheduled expiry or separate price cache is needed.
- No historical backfill: the owner reports that subscriptions are empty. Existing migration checksums remain unchanged. Old closed intervals never become restorable by migration alone.
- `loyalty_state` is a private display projection; it is not a debit authorization. The future financial path must recheck the active period and complete quote under the current Book/Chapter/wallet/account lock order and serialize against unfollow.
- A restoration is identifiable by a non-NULL loyalty root; the root identifies the original acquisition. Physical period timestamps and sources remain separate; historical attribution, notifications and derived event aggregates require their own acceptance.

## Remaining stages in this same integration PR

1. Complete unsubscribe confirmation, recoverable-state UI, notification preferences and separate canonical event delivery.
2. Implement account/book discount rules, administrator fence, schedule and transfer behavior.
3. Integrate exact single/batch quote comparison, receipts, financial snapshots, refunds and replay.
4. Integrate existing properties, author settings, reader/TOC and checkout surfaces.
5. Add aggregate subscriber/tenure/retention/source analytics and financial discount reporting.
6. Verify real PostgreSQL, Chromium, races, boundaries, privacy, query cost and full CI. Do not enable payments or deploy from this branch.

Preserve accepted old/new entitlement and financial contracts. Never combine or silently bypass discounts, count inactive gaps, invent historical data, or merge the old #348 branch. Close #348 as superseded only after the replacement is accepted.
