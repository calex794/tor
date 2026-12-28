# PERF-STATIC-05 / E-02 / E-03 / S012 — comment mention batches

Follow-up to the static advisory report in #1440. In the active public book
comment write path, the former implementation performed one SELECT per typed
handle and one INSERT per distinct verified recipient. Replace those two
loops with a bounded handle lookup and one INSERT SELECT FROM unnest, inside
the existing transaction. Skip both queries when their respective inputs
are empty. Preserve canonicalization order, existing participant/actor/book
authorization, five-recipient cap, spoiler semantics, conflict handling and
original recipient set on replay. No schema, API or dependency changes.

The input limit is the existing 2,000-character comment bound. A typed handle
has at least three characters plus its @ sign. The theoretical maximum
number of separate handle lookups is bounded by the comment length; repeated
handles are deduplicated before the batch. The recipient cap is five.
For H typed handle occurrences and R resolved recipients, the changed
operations are H+R statements before, at most two after (one if either set
is empty, zero if both are empty). This is a structural statement-count
comparison, not measured elapsed time or a whole-request speedup.

The real-PG test runs under the existing public_book_comments_pg e_02_
acceptance filter. It checks case folding, repeated handles and numeric
aliases, first-five ordering, invisible/nonparticipants, self and spoiler
handling, replay after visibility changes, and a comment without mentions.

The standalone PgMentions::verified_candidates repository was not changed:
its live reachability has not been established. No automatic broad rewrite.
