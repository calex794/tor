# DROP-U2: metadata-only tariff transition (#1613 / #1467)

## First slice: inspect only (DROP-U2a)

B selects owner-scoped current published bodyless encrypted text, exact
registry + release + manifest + canonical AAD; rejects holds, deletion,
working drafts, stale version, legacy or mixed FREE placement and images.
Physical selection is captured with generation, exact object, digest, size
and optional PACK identity. This is a read-only candidate, not an entitlement,
authorization, reservation, provider proof or tariff change. No caller in
production; G must still verify the selected bytes and B must recheck after I/O.
Real PG/MinIO fixture exercises SINGLE and PACK candidate snapshots and a
disposable raw tariff toggle; it does not certify the future transition.

## Transaction contract for subsequent implementation

- Keep the immutable version, body object, image references, reader manifest,
  release event, placement and saved/direct/Layer pins unchanged. Update only
  the tariff, price and optimistic revision. Never insert a new version,
  reserve a replacement version ID, PUT a body, or swap publication.
- Separate command identity and immutable tariff receipt from the old opening
  receipt (its schema requires two different version IDs and a staged FREE
  object). Do not alter historical migrations or retrofit fake FREE versions.
  Scheduled receipt keys bind book, authorization, occurrence, chapter, exact
  version, claim epoch and prior tariff revision. Manual receipt keys bind
  owner, command and expected revision. Replays return the original result
  without another debit, even after later tariff changes.
- Keep Book -> Slot -> Cap / checkout lock order; validate live owner,
  lease, policy and cap, expected revision/current pointer, and no working
  draft. Capture before provider I/O, acquire the write fences, recheck
  exact identities, policy, selected generation and source after I/O.
  No provider I/O under transaction locks. A changed selector or stale
  policy must conflict. A missing or unreadable ciphertext fails closed.
- Preserve D's canonical purchase/revoke/age/hold/Layer authorities.
  Audit B/G's paid_opening_exact_historical_body callers; current old receipt
  predicates are incompatible with same-version opening. Replace only with
  separately verified historical release proof and never grant entitlement
  merely because a storage row exists. Legacy signer and conversion remain.
- Reconcile guest-prefix producer/worker dedupe on re-opening the same version
  (especially a completed/dead event while PAID); do not emit ChapterPublished
  again. Ensure catalog/SEO/cache/guest derivative observe live tariff.
- Preserve prior C-08 and historical Layer rights; new purchases require current
  paid tariff under the same Book fence. Exercise both checkout orders, refund,
  hold, deletion, old signed grants, drafts, repeated switches and failures.
- Accept both directions, illustrated and selected PACK parity, then 1,000
  committed switches with zero new versions/PUT and immutable identities.
  Do not enable a worker, route, GC or production wiring until full acceptance.

## DROP-U2b: inactive immutable receipt

One new additive migration: chapter_tariff_transition_receipts. A receipt
retains a single exact version/object and physical snapshot, two prices,
expected/result edit revisions, owner and ownership epoch. Unique chapter
revision, owner command key and scheduled occurrence/chapter prevent duplicate
receipt creation even across lease epochs. Scheduled fields are mutually
exclusive with manual commands. The insertion guard checks the current
committed-side metadata, no draft/hold/mixed source, exact manifest/AAD and
selected placement; scheduled metadata must match a live bound slot/cap.
Rows cannot be updated, deleted or truncated. No old receipt or ACL changes.

This is NOT proof of a prior price, provider read, cap debit or authority:
only the future B-owned atomic CAS can create a trustworthy transition.
No runtime code consumes these receipts or changes tariff. Disposable
PG/MinIO fixture exercises manual receipt identity in both directions,
wrong current metadata/generation, rollback on command reuse and immutability.
Mandatory DROP_U_TARIFF_RECEIPT_OK. Positive scheduled execution, G proof,
atomic application writer, replay API and historical entitlement integration
remain unimplemented. FK retention is deliberate but must be reconciled with
the hard-deletion contract before activation. D-001 inventory classifies the
validated composite version FK as `tariff-history-anchor` with RESTRICT.
This is schema evidence only, not a reader entitlement or deletion gate.
A persisted receipt prevents physical deletion of its referenced edition;
book, object, PACK, authorization and slot references also restrict deletion.
Do not enable receipt writers, retirement or hard-deletion changes until
those obligations and the receipt lifetime have been explicitly reconciled.

Runtime TRUNCATE is denied by ACL before any trigger runs; the fixture also
checks the installed enabled BEFORE TRUNCATE guard. No privilege is widened.

## DROP-U2c1: inactive manual B CAS

The manual post-G kernel captures ownership epoch and guest policy with the
candidate. After trusted selected-source G verification, it checks the exact
plaintext digest, locks Book, current chapter/publication/version and existing
selector, rereads the entire candidate in the transaction, then atomically
updates price/access/revision and inserts the receipt. The version FK fence
covers first selector insertion; the selector row fence covers generation CAS.
A same-key exact receipt returns its original ID without a new write, even
after another tariff transition; a different payload or stale ownership epoch
conflicts. The ordinary FREE guest-prefix producer participates in the same
transaction; terminal-event repair/reopening semantics remain a separate gate.
The real selected PACK fixture invokes the inactive kernel after actual G reads
in both directions, checks stale generation, wrong plaintext, command mismatch,
exact replay, receipt identity and one retained version. Mandatory
DROP_U_MANUAL_TARIFF_CAS_OK. The digest is not evidence that a caller used G;
no HTTP/worker caller is added. Trusted G command orchestration, historical
rights, scheduler, deletion retention and full activation remain unimplemented.

## DROP-U2c2: explicit verified manual command

The owner-scoped B snapshot now includes canonical G metadata (nonce/AAD/KEK
identifier, never a DEK). The web composition accepts only the concrete
selected G source, not a caller-supplied plaintext body or legacy SINGLE port.
It checks a live owner/epoch and exact committed command before network I/O,
then compares the live B snapshot, verifies/decrypts the selected bytes and
passes transient plaintext to B's atomic CAS. Replay returns the old receipt
without G I/O; mismatched command reuse fails. The post-I/O CAS still fences
owner, policy, version, revision and selected placement. No route or runtime
activation. The real PG/MinIO selected PACK fixture proves both tariff
directions, fail-closed missing Range source, non-owner and stale generation,
and successful replay even when the selected provider is unavailable.
Mandatory DROP_U_VERIFIED_TARIFF_COMMAND_OK. Separate SINGLE and checkout race
proof, illustrated parity, historical rights, guest repair, scheduled cap/slot,
retention and production activation remain acceptance gates.

## DROP-U2c3a: concurrent commands and selected SINGLE/PACK proof

The real PG/MinIO fixture exercises two simultaneous identical command keys
(one receipt ID), then two competing keys against the same paid revision
(one committed opening and one conflict). It repeats the checks in selected
PACK and restored SINGLE, counts new receipts and retains exact edition
identity and placement metadata. A live Range read moves PACK -> SINGLE ->
PACK while keeping the ciphertext identical; the stale tariff command must
conflict, with no price/revision/receipt mutation. An unavailable PACK source
must not affect explicit SINGLE. Both current paid and current free versions
with illustrations remain ineligible until asset parity is independently
proved. Mandatory DROP_U_TARIFF_SINGLE_PACK_RACES_OK and
DROP_U_TARIFF_ILLUSTRATED_DENIAL_OK. This is not a checkout-race, illustrated
transition, 1000-switch benchmark or production activation proof.

## DROP-U2c3b: checkout versus same-edition opening

The existing D checkout Book SHARE fence is tested against B's Book UPDATE
fence in both forced orders, for selected PACK and restored SINGLE. A live
Chapter blocker stops the opening only after it owns Book UPDATE; D must
wait behind it and then reject the now-free offer without a wallet debit,
purchase fact, ledger entry or command receipt. In the reverse order a live
Wallet blocker keeps the paid checkout holding Book SHARE; the opening
must wait, then change only tariff metadata. Exactly one purchase/ledger
entry is retained against the original edition; replay returns the same
purchase without another debit. The B receipt count advances once and the
edition/physical snapshot remains unchanged in either order. Mandatory
DROP_U_TARIFF_CHECKOUT_BOTH_ORDERS_OK. This does not yet prove historical
D/G reader delivery after the tariff changes; that remains DROP-U2d.
No checkout runtime, schema, entitlement or production routing change.

## DROP-U2c3c1: read-only illustrated preflight

A separate owner-scoped repeatable-read snapshot binds the selected body,
all exact immutable image ordinals, UUIDs, MIME types, hashes and encrypted
object metadata. Reject invalid membership rather than silently filtering it.
The existing text-only candidate and receipt still exclude illustrated
editions. The explicit G composition verifies selected text and each
referenced image through the same configured private source, with exact
marker-to-membership equality, bounded sequential image memory and a 60s
overall proof budget. It returns metadata only after a fresh coherent B
snapshot matches, and never writes, signs or grants reader access.
Real PG/MinIO proof runs for both paid and free tariffs, rejects another
owner, missing image reads and corrupted ciphertext, and confirms no receipt
or metadata change. Mandatory DROP_U_TARIFF_ILLUSTRATED_PREFLIGHT_OK.
The next slice must bind the image snapshot to immutable receipt/replay
and the post-I/O transaction before allowing an illustrated tariff change.

## DROP-U2c3c2: inactive atomic illustrated tariff CAS

Migration 903 preserves the earlier receipt and adds canonical JSONB image
identity (empty array for text). The SQL guard independently requires the
complete valid immutable image set, including ordinals, UUIDs, MIME, both
digests, size, nonce/AAD and KEK identifier. It fails closed for invalid
membership; the existing body/placement/owner/scheduled-slot checks and
immutability triggers remain. A separate internal illustrated command uses
the verified G preflight, then the shared Book/edition/selector CAS repeats
the full B snapshot before changing price and inserting the exact receipt
in one transaction. Text-only and illustrated replay are not interchangeable.
No provider locks held across I/O; no new object or revision, no re-encryption,
no signing, no route or worker. The real PG/MinIO fixture exercises both
directions, bad/missing image denial, identical image/edition snapshot,
one receipt per change, and replay with all provider reads forbidden.
Mandatory DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK. Historical D delivery, guest
repair, scheduled opening and production acceptance remain separate gates.

## DROP-U2d1: direct-purchase historical physical binding

Migration 904 extends the existing B/G historical metadata predicate, keeping
the old automatic-conversion branch unchanged. A real paid-to-free tariff
receipt binds only exact already released editions (release at or before the
receipt). For the receipt's own version the object, digests and size must
also match. The predicate grants no reader right, bypasses no D purchase
revocation, and does not change A, D, C authorization or expose routes.
Existing selected PACK/SINGLE checkout races now additionally exercise actual
D/B/G text retrieval after opening, verify the original edition/text and deny
a foreign actor and a revoked purchase. The illustrated SINGLE fixture buys
the exact version before opening and verifies its original text and PNG after
opening, including the legacy B image reference, then checks outsider and
revoked denial. Mandatory DROP_U_TARIFF_PURCHASED_SINGLE_PACK_OK and
DROP_U_TARIFF_PURCHASED_ILLUSTRATED_OK. These are service-level direct-purchase
checks, not a financial refund settlement, historical HTTP/Chromium parity,
older superseded edition race proof, or saved-free transition acceptance.
Those and scheduled opening/guest repair/stress remain separate gates.

## DROP-U2d2a: synchronous bounded derivative on manual opening

The inactive manual CAS already receives the verified exact markdown from G.
Derive the existing GUEST-PREFIX-1 projection before taking locks. After
the normal Book/current edition/selector/policy recheck and tariff receipt,
store the same immutable bounded projection in the same transaction, only
for a live eligible basic FREE chapter outside the guest-open cutoff.
Use the same writer and exact-source trigger as the ordinary worker; an
identical derivative is reused, an incompatible existing row fails closed.
Unsupported markup remains an empty terminal projection. No new read,
publication event, queue key, reset, delivery receipt, worker or access
policy; prior terminal outbox history remains unchanged. PAID excludes
the derivative at read time and exact command replay does not write again.
Existing publication/sweep producers remain unchanged. The real selected
PACK and restored SINGLE fixture checks a pre-existing dead event, immediate
bounded guest text after opening, denial while PAID, immutable edition,
projection reuse and exact replay. Mandatory
DROP_U_TARIFF_GUEST_PREFIX_SINGLE_PACK_OK. Illustrated derivative and
guest HTTP/SEO integration, scheduler and production activation are separate
acceptance gates; no full activation or GC.

## DROP-U2d2b: exact selected source and tariff SEO evidence

The encrypted F evidence fingerprint previously bound chapter edit_revision
but not the physical encrypted selector. Append generation, canonical
object and nullable PACK identity only when the exact edition has a selector.
Legacy and generation-zero SINGLE fingerprints remain unchanged; the extra
indexed lookup is confined to encrypted editions. The same fingerprint
guards SSR preparation, evidence persistence, refresh and live sitemap
membership. It is not content authority or proof of a provider read.

The existing disposable PG/MinIO selected-source fixture exercises real
SINGLE proof, PACK selection, stale evidence denial, fresh PACK proof,
actual manual FREE -> PAID -> FREE with unchanged version/object/selection,
stale evidence rejection and fresh reproof, then SINGLE -> same PACK ABA
and explicit final SINGLE restoration. Mandatory
DROP_U_TARIFF_SEO_SELECTION_OK. No new SEO route or production source
activation; the explicit selected G source in the fixture supplies the
bytes. Guest HTTP and illustrated projection parity remain distinct gates.

## DROP-U2d2: saved FREE rights across the actual manual tariff writer

The existing C saved-encrypted authority is deliberately independent of the
current tariff. No new entitlement, migration or production route is needed.
Exercise the actual writer in both selected PACK and explicit SINGLE after a
real verified open intent, confirmation and library pin. A bookmarked reader
with an unconfirmed intent cannot gain a saved right after the chapter is
paid; ordinary current access is denied even to the saved reader, whose
exact saved-mode text remains readable. Check foreign and wrong-edition
denial, selected PACK outage without fallback, moderation hold, unbookmark
removal, and one unchanged edition after reopening. The illustrated fixture
now uses the real verified illustrated writer rather than a direct SQL
price update before the existing saved-text, PNG, HTTP and Chromium checks.
It retains the existing no-pin, hold and revoked-session denial tests.
Mandatory DROP_U_TARIFF_SAVED_SINGLE_PACK_OK and
DROP_U_TARIFF_SAVED_ILLUSTRATED_BROWSER_OK. These are additional acceptance
tests, not activation of manual tariff routes or scheduled opening.

The consolidated text fixture also checks exact replay, retained pin equality
after reopening, absence of purchased facts, session revocation and
independent unbookmark-before-reopen denial. The redundant untested
DROP_U_TARIFF_SAVED_FREE_SINGLE_PACK_OK fixture is superseded by the
single canonical saved-text marker; the original branch commit is retained.

## DROP-U2d3a: purchased browser history through actual tariff transitions

The existing real PG/MinIO/Chromium paid source harness exercises actual
PAID -> FREE -> PAID commands. The direct purchase reads the original
selected PACK text after opening, including desktop/mobile and unavailable
provider denial, then the original text in explicit SINGLE after closing.
A foreign actor cannot read that purchase in either tariff. The illustrated
direct-purchase fixture performs both actual changes, retaining the exact
text/asset snapshot and repeating same-origin PNG browser checks on
desktop/mobile, including the corrupt-image path. Existing Layer, first
exposure and revocation tests remain. Mandatory
DROP_U_TARIFF_PURCHASED_TEXT_BROWSER_OK and
DROP_U_TARIFF_PURCHASED_IMAGE_BROWSER_OK. No new reader entitlement, schema,
production route or tariff activation. Earlier superseded-edition proof and
actual financial refund parity remain separate tests; scheduler/stress follow.

## DROP-U2d3b: actual superseded edition and support-linked financial refund

The existing illustrated paid fixture buys V1 with creator posting enabled,
then publishes V2 using the real bodyless author edit. A second reader
buys V2. Opening V2 via the verified tariff CAS must preserve the purchased
V1 text and PNG, exact original object and purchased browser edition, and
deny cross-version and foreign image requests. Exactly two editions remain.
The existing support-linked D refund preparation and atomic approval
reverse V1's real payment, credit 175, reverse platform 35 and creator 140,
and deny purchased text and PNG; an identical retry cannot double-credit.
The administrator uses the actual A password verification and bound
step-up issuance service, not an HTTP password reauthentication test. V2's separate purchase
and balance remain intact. Reclosing V2 must not restore the refunded
purchase. Mandatory DROP_U_TARIFF_SUPERSEDED_PURCHASE_OK and
DROP_U_TARIFF_FINANCIAL_REFUND_OK. No new financial policy, migration,
production route or deployment. Scheduled opening and stress remain.

## DROP-U2d3b: actual D-06 refund after tariff opening

After all prior selected-source cases, use isolated approved finance terms,
real D-08 checkout and A administrator password step-up. In each selected
PACK and explicitly restored SINGLE, two buyers acquire the same exact
encrypted edition while PAID, then the real B/G command opens it. Request
refunds after opening. The protected historical read plus the actual C-06
first-exposure commit blocks one approval; the unopened purchase receives
one internal wallet credit with exact platform and creator reversals
(175 = 35 + 140 minor RUB). Exact approval replay cannot credit twice.
The real D-06 revocation denies historical access and protected exposure,
but does not deny independently authorized current FREE reading. Closing
again does not resurrect the refunded right; the unrefunded purchase stays
readable. Reopen, preserve version/object/digests/selector and recheck all
money facts. Test-only policy and admin role, scope restricted to disposable
local PG/MinIO; deactivate the admin on scope exit. No external settlement,
HTTP mounting, synthetic revocation insert, policy rollout, or production
activation. Mandatory DROP_U_TARIFF_REFUND_SINGLE_PACK_OK. The paid HTTP
first-exposure tests remain independent.

## DROP-U2d3c: live Layer terms across the actual manual tariff writer

Exercise two real prepaid D-05 terms on one exact encrypted edition and
a non-member. In selected PACK, buy while PAID, verify exact C/D/G text,
reject direct-purchase identifiers in Layer mode and reject a selected
provider outage without fallback. A Book hold independently denies the
active term. Append a legal revocation to one fixture term, then open the
chapter with the actual B/G command: independent FREE reading succeeds
and the paid Layer endpoint authority does not grant FREE bytes. Close
again: the active term regains the exact paid edition and the revoked term
and outsider remain denied. Restore SINGLE explicitly and repeat the
opening/closing cycle with the unused PACK provider unavailable. Assert
immutable term snapshots, one debit per term, no direct purchase, exact
tariff replay, six tariff revisions and two placement generations with
one unchanged edition and canonical ciphertext identity. Leave SINGLE
and FREE for the subsequent independent refund fixture. Mandatory
DROP_U_TARIFF_LAYER_SINGLE_PACK_OK. The fixture's legal revocation is
not a financial Layer refund; browser/session and expiry behavior retain
their separate pre-existing evidence. No new terms semantics, route,
migration, source activation, deployment or GC.

## DROP-U2e1: exact bound scheduled text opening (inactive)

Reuse the existing immutable scheduled receipt identity, with no synthetic
manual command key, version allocation or legacy FREE upload. Preflight
locks Book -> live authorization -> Slot -> Cap -> edition and validates
the supplied exact current text candidate, then releases all locks for G.
After selected source verification, the same locks and full CAS are taken
again. In one transaction write price/access/revision, scheduled receipt,
debit finite cap (leave unlimited at -1), advance and close the slot, and
publish the verified guest prefix where required. Exact replay returns
the original receipt before G even after slot closure; stale lease/count
or changed snapshot fail closed. Legacy preparations and scheduled
receipts cannot be mixed in the same occurrence. Mandatory
DROP_U_TARIFF_SCHEDULED_ATOMIC_OK: a real bound two-chapter SINGLE fixture
tests stale epoch/count, unavailable provider without debit, two exact
same-edition openings, legacy reservation denial, closed-slot replay and
exact read count with a provider forbidding PUT/HEAD/signing.
No timer, production worker or selection rule; illustrated/PACK scheduled
proof, policy/draft/lease races, recovery and 1000-switch acceptance remain.

## DROP-U2e2a: scheduled text opening from selected PACK

Reuse the independently accepted SINGLE fixture and the same atomic
scheduled writer. Publish two separate encrypted chapters, prepare and
independently verify one immutable two-member PACK and select each exact
edition before claiming the scheduled occurrence. Keep the prior SINGLE
case and marker. The selected case rejects the stale pre-selection snapshot
without provider I/O; uses two actual bounded Range reads for two committed
openings, one intentionally failed Range call without any cap/slot/receipt
change, and exact replay without further I/O. The read-only SINGLE wrapper
panics on any attempted GET while PACK is selected, and on PUT/HEAD/sign
in either case. Preserve the existing stale epoch/count, receipt and
legacy-reservation fences, unchanged edition/object/digests/placement and
closed-slot replay checks. PACK construction is fixture setup, not an
opening-side PUT. Mandatory DROP_U_TARIFF_SCHEDULED_PACK_OK in addition
to the existing SINGLE marker. No production source changes, worker
activation or rollout in this increment. Illustrated scheduled proof,
live policy/lease races, candidate/recovery and stress remain separate gates.

## Consolidated historical and scheduled acceptance

Keep the two independent D-06 refund fixtures: the unopened/opened purchase
SINGLE/PACK matrix and the support-linked superseded-edition/image/browser
case. The latter helper uses a distinct file name; neither accepted money
proof is overwritten. All prior required markers remain mandatory. No
new runtime changes in this consolidation.

## DROP-U2e2: scheduled PACK and illustrated opening (inactive)

The scheduled CAS shares the full illustrated candidate validation and
canonical asset_snapshot with the manual writer. Text and illustrated
replay cannot impersonate each other. G verifies the selected body and
every exact asset before the atomic B price/receipt/cap/slot transaction.
The existing real PACK fixture opens a bound one-chapter occurrence with
counted range reads, a deliberately unavailable SINGLE source and a
failed Range attempt. No SINGLE fallback, PUT, HEAD or signing; exactly
one successful scheduled read, no extra read on replay. The real illustrated
fixture checks missing/corrupt image denial without a debit, exact image
receipt, original edition and closed-slot replay with GET forbidden.
Mandatory DROP_U_TARIFF_SCHEDULED_PACK_OK and
DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_OK. No new schema, policy, timer, route,
or production activation. Combined illustrated PACK and policy/lease/draft
race proof, ordered selection/recovery and stress remain separate gates.

## DROP-U2e3a: ordered selection and lease recovery (inactive)

One explicit step recovers the live committed count under the existing
claim, resolves the owner from bound authorization, and chooses the first
unopened PAID chapter ordered by chapter_no and id. Already receipted
chapters in this occurrence cannot be charged again, even if reclosed.
Held, hidden, draft, unsupported or missing editions are not silently
skipped; a failed selected source stops the step. No paid chapters at all
allows the existing empty-close operation; if all remaining paid chapters
were already opened and reclosed, return a distinct non-mutating
AlreadyOpenedOnly status, not false exhaustion. The scheduled writer
requires the same next chapter before and after G I/O under the Book
fence. The one-step dispatcher handles text and illustrated snapshots,
never claims a new lease or falls back to the legacy copy writer.
Real PG/MinIO fixture publishes chapters out of insertion order, rejects
a later chapter, held head and source failure, then opens the first
chapter, recovers its committed count, expires the disposable lease and
reclaims the same occurrence through the real claim API. The old command
returns its original receipt and the new epoch opens only the second
chapter. Exact two successful reads, two receipts, two editions, no extra
debit or write. Mandatory DROP_U_TARIFF_SCHEDULED_ORDER_RECOVERY_OK.
This is one inactive step, not a production polling loop. Mid-I/O policy,
owner, draft and lease fences, reclosed-only/empty edge cases, combined
illustrated PACK and bounded worker integration/stress remain acceptance
work. The strict chapter-number ordering and no-skip policy are explicit
conservative choices until production review.

## DROP-U2e3b: deterministic mid-read fences (inactive)

Real disposable PG/MinIO tests rendezvous two verified SINGLE reads before
returning bytes to the writer. Both exact commands must return one receipt;
only one cap debit and one price revision may commit. A test-only provider
wrapper also commits a chapter hold or expires the current slot lease after
reading verified bytes but before returning them. Both stale commands must
fail without changing the receipt, cap, slot progress or edition. Release
the hold and reclaim the expired lease through the real claim API; only the
new epoch can finish the remaining chapter. No PUT, HEAD, signature or PACK
fallback during the witness. The fixture uses controlled SQL for the hold
and expiry, not a production moderation or policy endpoint.
Mandatory DROP_U_TARIFF_SCHEDULED_MID_READ_FENCES_OK. Policy replacement,
owner transfer, working draft and illustrated/PACK concurrency, empty and
reclosed-only edge cases, worker integration and stress remain separate gates.

## DROP-U2e3c: live author mutations after provider I/O (inactive)

Pause the real selected SINGLE provider after reading bytes; a second
barrier releases it only after the actual author service commits. Bound the
rendezvous by a timeout. Three isolated books exercise a published bodyless
revision, disabling the current opening policy through authenticated CAS,
and canonical owner transfer through A-issued password-bound step-up and B.
Each stale opening must fail without a tariff receipt or cap debit, retain
PAID access and the exact live edition. Reuse the still-valid claim after
an edit only if the occurrence is still live; the witness instead disables
its policy after verifying stale denial. The edit's legitimate new edition
is counted separately from the rejected tariff operation. No production
source changes, timer, route, schema or dependencies. Mandatory
DROP_U_TARIFF_SCHEDULED_AUTHOR_RACES_OK. Working-draft, selector and
illustrated PACK races, empty/reclosed-only cases and stress remain gates.

## DROP-U2e3d: empty, reclosed and working-draft slot edges (inactive)

Independent of the pending live-author-race checkpoint, three real isolated
PG/MinIO fixtures exercise the exact scheduled step. A genuinely empty book
closes its due slot without spending the cap or reading a provider. A paid
chapter opened by the occurrence and subsequently reclosed by the real
manual tariff service yields AlreadyOpenedOnly, not ClosedEmpty and not
another debit; after a separate manual opening the slot can close empty.
A prepared bodyless edit supplies an actual new version; a test-only SQL
working-draft row deliberately makes the first paid chapter ineligible.
The planner must return Blocked without provider I/O or skipping the later
chapter. Removing that controlled fixture restores the normal ordered path.
Version counts distinguish the prepared edit from tariff operations. The
working-draft row is a defensive DB-state witness, not a production author
workflow. Mandatory DROP_U_TARIFF_SCHEDULED_SLOT_EDGES_OK. No new runtime
path, schema, dependencies or policy. Illustrated PACK, selected-placement
races, worker integration and stress remain gates.

## DROP-U2e4: illustrated selected PACK and placement fence (inactive)

Real disposable PG/MinIO fixture: one bodyless paid chapter references two
immutable PNGs, a second paid chapter supplies a neighboring frame. Upload
and independently verify both existing ciphertexts as one PACK; select only
the illustrated member. The exact scheduled opening must read the selected
range and both individual image objects. A failed range, missing second image
or corrupt second image preserves price, cap, slot and receipt count. Changing
selection to SINGLE during the second image read must reject the old snapshot;
reselect the same PACK at a newer generation and reject stale retries without
I/O. The ordered step then opens only the first chapter. Exact receipt binds
both assets, PACK identity and generation; replay needs no provider traffic.
No writes, HEAD, signing or SINGLE body fallback in the read witness. Images
remain separate encrypted assets; this is not a new image PACK format.
Mandatory DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_PACK_OK. No runtime activation,
new schema, policy or dependency. Reconcile independently accepted author
and slot-edge checkpoints before worker integration; full CI remains required.

## Consolidated ordered and illustrated acceptance

The two-chapter selected PACK witness remains independent of the existing
one-chapter PACK catalog witness. Both must execute and retain their exact
receipt, read-count, edition and cap assertions. Mandatory
DROP_U_TARIFF_SCHEDULED_TWO_CHAPTER_PACK_OK additionally confirms the older
two-chapter coverage. Retire only exact abandoned author-race fixture slots
after assertions; the separate main #1816 fix isolates foundation lease
checks without changing or deleting unrelated history. Retain all financial,
historical, browser and new scheduled gates. No activation or deployment.

## DROP-U2e5: repeated same-edition tariff stress (inactive)

Execute 500 committed manual transitions on the already opened SINGLE
witness and 500 on the already opened selected PACK witness. Alternate
FREE and PAID with unique commands, return both editions to FREE, and
replay the first and last command using an unavailable provider. The
read-only providers forbid PUT, HEAD and signing. SINGLE must never
fetch a PACK frame; PACK must never fall back to SINGLE. Assert exactly
500 additional reads per placement, 500 additional receipts per edition,
no extra version, and unchanged complete candidate identity except tariff
and revision. The previously completed scheduled slot and its cap remain
unchanged. Report elapsed time for each 500-switch loop, not a production
load or throughput claim. Mandatory DROP_U_TARIFF_STRESS_SINGLE_OK and
DROP_U_TARIFF_STRESS_PACK_OK. Illustrated PACK proof and worker activation
remain separate gates. No production code, dependencies or schema change.

## DROP-U2f1: bounded claim and drain tick (inactive)

One explicit trusted tick claims at most one already persisted bound due
slot using database time. It runs the existing exact ordered step no more
than the initial claim's max_work (20), under a single 90-second deadline
including claim acquisition, below the 120-second slot lease. Report the
number of observed successful steps and a distinct stop reason. Failure,
blocked frontier, reclosed-only, stale/finished lease, or deadline ends
this tick; no in-tick re-claim or fallback to the legacy copy writer.
A timed-out transaction can have an ambiguous outcome; never treat the
report as a debit ledger. The next eligible claim recovers actual progress
from PostgreSQL after expiry. Real PG/MinIO witness uses 21 chapters in
one occurrence: 20 verified opens, unchanged final chapter and one unit
of cap, blocked head, provider failure, then a later lease completing the
last chapter with one receipt. No new edition, PUT, HEAD or signing.
Mandatory DROP_U_TARIFF_SCHEDULED_TICK_OK. This is a callable worker tick,
not a runtime registration, timer, policy discovery or due-slot planner.
No automatic activation or production cutover. The conservative one-slot
per tick and 90-second budget require load review before enabling.

## DROP-U2f2: bounded settings discovery and planning (inactive)

Scan at most 32 rows of the existing book settings primary-key order per
explicit page, strictly after the caller's cursor; return zero at the end
of the sweep. Unconfigured books are not scanned. Each book gets its own
short transaction; use Book SKIP LOCKED, live public/active lifecycle and
owner checks, exact ownership epoch, inherited policy lock and existing
trusted due-slot preparation. Off, unavailable inheritance, disabled or
zero cap, hidden/held books and busy Book locks do not seed work. A one-second
local lock timeout bounds lock waits; per-book errors are reported without
blocking later entries. The next sweep revisits skipped/failed rows. The
existing exact authorization and cap rules preserve a pending target and
never refill consumed budget. No chapter reads, tariff mutation, provider
traffic or legacy copy fallback. A real PostgreSQL foundation test exercises
34 configured books across two pages, busy-row skip/revisit, missing settings,
Off, disabled, cap zero, non-public and held books, inherited versus override
settings, replay and revision changes. This is discovery plus preparation,
not periodic runtime wiring. Page size 32 and lock timeout are provisional;
measure sweep delay and contention before activation. Cursor is caller-owned
and a restart can safely rescan from zero. No schema or dependency changes.

## DROP-U2f3: bounded periodic orchestration (inactive)

One explicit background task owns an in-memory settings cursor. Each cycle
prepares one 32-row settings page with a 45-second total deadline, then
independently executes at most one persisted bound occurrence using the
existing 90-second / 20-step tick. A planning error or deadline retains
its cursor and does not suppress already authorized due work. Earlier
committed per-book plans remain durable; repeating the page is idempotent.
A complete sweep resets to zero. A 15-second sleep before each cycle
prevents overlapping cycles and catch-up bursts; the first cycle is also
delayed. Observed counts are diagnostic, not a financial ledger. Shutdown
can cancel a pending task; exact DB fencing and lease recovery remain the
source of truth. No new storage writes, copy fallback, migration or dependency.
Real PG/MinIO witness uses two configured books: replay an overdue prepared
occurrence and actually open it, create a future occurrence using the live
planner without opening it early, check cap, receipts and exact versions,
then confirm idle after the last cursor. Mandatory
DROP_U_TARIFF_SCHEDULED_CYCLE_OK. The explicit start API is not registered
in main, and no operator flag enables it yet. Runtime selected encrypted
FREE and PAID text/assets, guest prefix, SEO and saved/history composition
must be verified together before startup wiring or production activation.
The 45s planning budget and 15s pause are provisional; measure sweep latency,
contention and replica fairness before choosing production values.

## DROP-U2f4–U2f6: unified selected reader and derivative preparation (inactive)

The consolidated reader uses the stricter, default-off
TOR_DROP_U_SELECTED_READER_ENABLED from DROP-U2f6. It requires enabled PAID
grants, authenticated PostgreSQL, both s3-paid and s3-free, and configured
FREE routes. The alternative draft-only TOR_DROP_U_VERIFIED_READER_ENABLED
is superseded; it was never merged into main and is not a second runtime mode.
The paid startup snapshot shares its SDK client, signer and keyring; selected
SINGLE/PACK text and independently verified images attach to existing FREE
current/saved, PAID direct/live Layer and optional archived Layer routes.
The selected FREE shell always uses the same-origin verified source, even
for open or saved text-only editions; no encrypted SINGLE bearer grant is
mounted in selected mode. Existing legacy FREE routes and the independent
archive gate are unchanged. The shared assembly is used by the real image
Chromium and exact selected SINGLE/PACK HTTP witnesses. The scheduled
illustrated PACK fixture reads its newly opened body and both images through
the same assembly; unavailable selected PACK returns 503 without SINGLE
fallback. Mandatory DROP_U_RUNTIME_VERIFIED_READER_OK is additive to the
already accepted DROP_U_TARIFF_SCHEDULED_CYCLE_OK and other markers.

Reuse the same selected chapter source Arc for already prepared guest-prefix
and chapter SEO workers. Only the selected-reader flag and existing worker
readiness gates can select this path; an absent worker remains absent. No
second SDK client, signer, keyring or worker; existing leases, monitoring,
cancellation, shutdown and legacy FREE source support are unchanged. The
startup wiring regression checks sharing and one start site per worker.
No tariff worker registration, activation, schema migration, key rotation,
provider writes or deployment. Full exact-head CI, actual binary PG/MinIO
browser/startup acceptance, retained-version and load/recovery evidence,
and operator configuration review remain required before activation.

## DROP-U2f7: explicit managed tariff runtime (default off)

TOR_DROP_U_SCHEDULED_TARIFF_ENABLED is a separate strict 0/1 opt-in.
Require the selected-reader runtime and bodyless PAID author mode with
all their existing grants/auth/database/S3 gates. For the initial rollout,
also require both prepared guest-prefix and chapter SEO workers. Probe the
planner/claim/receipt schema with a four-second deadline and no mutation.
The worker shares the existing selected text source Arc; do not construct
another SDK client or keyring. Keep a pending value until the HTTP listener
binds, and register exactly one handle with managed Backgrounds. On HTTP
shutdown/error abort and join it; PostgreSQL leases and exact committed
receipts recover interrupted work. The old S058 publication worker remains
independent and does not become a tariff-copy fallback.

Record the explicit default-off/readiness/start status and completed local
cycle outcomes on the existing password-protected operator overview. A
replayed plan or held frontier is not proof of progress, a deadline or
technical failure must remain visible, and the 180-second local staleness
threshold exceeds the configured 150-second full-cycle budget. Counters do
not replace the durable cap/receipt ledger or prove remote-worker health.
No migration, dependency or production configuration change. Actual binary
PG/MinIO startup/restart/HTTP acceptance, scale/fairness testing and the
operator deployment-environment allowlist review remain activation gates.

### Deployment admission for selected reader and scheduled tariff

The existing read-only VPS environment guard admits both reviewed default-off
flags as strict booleans. Selected-reader admission requires explicit PAID
grants plus the FREE bucket/origin; the existing PAID bucket/origin/key and
S3-only author dependencies are not relaxed. Scheduled tariff additionally
requires explicit selected reader, S3-only author, guest-prefix and chapter
SEO preparation flags. The existing SEO worker admission validates the public
SEO mode and reviewed generation. Preparation does not require public chapter
SEO HTTP readiness; it remains separately controlled. The guard checks files
without rewriting values or logging secrets. A valid configuration is not proof
of provider access, schema readiness, binary acceptance or permission to enable
production. No configuration is installed by this change.

## DROP-U2f8: real managed process and restart witness

Run the actual tor-web executable against the existing attested disposable
PG18/loopback MinIO fixture after the accepted explicit cycle witness has
observed no due bound claim. Use the same encrypted test bucket and V1 test
key as the parent scenario; clear the child environment, disable the legacy
S058 executor, and request the selected reader and both derivative workers.
Create a two-chapter bound occurrence, hold its second chapter, and confirm
that an omitted tariff flag leaves the first chapter paid across one polling
period. A separately rejected boot with SEO preparation disabled must not
change either chapter. Enable the worker: wait for one committed receipt,
serve the exact FREE body via the real anonymous same-origin HTTP route,
then send SIGTERM and require a successful process exit. Only after exit,
release the test hold and expire the exact test lease to avoid a 120-second
fixture sleep. Start a new process and observe the second commit, both
exact original editions, one cap debit per chapter and the closed slot.
Inspect the password-protected local operator row; no global queue cleanup.
Mandatory DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK and negative missing-marker gate.
This covers SINGLE and controlled lease expiry, not a natural 120-second
outage, actual browser/TLS, large catalog or production throughput.

## DROP-U-QUEUE: bounded ready batches over the durable slot index

Reuse the existing PostgreSQL due-slot index, exact authorization, epoch,
cap, receipt and selected-source implementation. Do not introduce a second
execution queue. The planner uses an indexed keyset prefix of at most 256
settings as a snapshot hint, bypassing ineligible, already-planned and
exact exhausted-cap rows before opening at most 32 individual planning
transactions. Recheck all actual authority inside the original Book-locked
planner. Advance only through visited candidates; wrap at exhaustion.
This retains a bounded reconciliation sweep for policy/owner changes; it is
not a fully event-driven persisted planning queue. Existing explicit test
API and 32-entry planner remain available as the baseline witness.

The managed runtime polls one planning future and two independent bounded
slot ticks concurrently in the same parent task. PostgreSQL SKIP LOCKED and
the existing 120s lease fence remain the sole claim authority. At most 20
chapters per claim, 90s total per tick, 45s planning budget. One completed
batch records health; any error/deadline is visible. Sleep 100ms while a
sweep remains or a slot was claimed, otherwise 15s; errors use 15s backoff.
No spawned child tasks, unbounded fanout, changed tariff authorization or
provider writes. A held book retains its existing lease-based retry while
other due books progress. No new schema or dependencies. Test three due
books including a held oldest frontier, distinct claims, exact read and
receipt counts, cap conservation, inherited-policy revision reconciliation,
and no lost tail beyond the 32-transaction bound.
Require DROP_U_TARIFF_READY_BATCH_OK in the paid lane and missing-marker
gate. Verify accepted real-process restart witness again.
The 256-row bound applies to materialized candidate rows, not all SQL work;
measure actual sparse/dense sweeps, due-queue latency, CPU/RAM and reader
interference before rollout or raising concurrency. No production activation.

## DROP-U2f9: sparse-catalog planner scale witness

Exercise the existing accepted planning API on disposable PostgreSQL with
100,000 synthetic books, 1,024 explicit settings and four real enabled
policies. Start at the pre-fixture maximum ID. One locked first book must
not prevent later pages from reaching the last enabled book. Require exact
keyset coverage, 32-entry pages, an empty terminating page, recovery of the
busy book on replay, unchanged caps, no duplicate slots or receipts. Report
actual SQL/page-sweep elapsed time without the 15-second runtime pause.
The current one-page-per-cycle runtime has a separate scheduling latency
floor: 1,024 settings require 32 non-empty cycles (at least 480 seconds
including initial delay), and 100,000 settings require 3,125 such cycles
(at least 46,875 seconds). These bounds concern configured settings, not
unconfigured catalog books. The fixture does not establish production
throughput, worst-case due queue latency, or readiness to activate at that
scale. Before enabling at high cardinality, shorten sweep latency without
relaxing the existing bounded execution/lease or authorization fences.
The fixture removes only its disposable, never-authorized scale books and
preserves the four disabled authorization/slot histories. No production
source, migration, dependency or activation change.

### Paired baseline/ready replay on the same catalog

Preserve the original cold/locked sweep. After all four active slots have
been prepared, compare the baseline 32-row API with the ready 256-row API
in baseline/ready/ready/baseline order. Every pass must visit the identical
1,024 IDs in order, terminate in 33 versus 5 pages (including the empty
terminator), preserve exact slot/cap/epoch snapshots and leave only four
authorizations, four slots, four caps and zero receipts. Report all four
elapsed times in microseconds via DROP_U_TARIFF_PLANNER_AB_OK. No claim
of speedup before execution, and no timing-dependent CI assertion. This
isolates repeated planning cost; due execution concurrency and reader
interference need separate load evidence. Remove only the synthetic retired
settings after disabling them, so explicit high fixture IDs cannot pollute
later keyset tests. Preserve the four authorization/slot histories.

### Final disposable scale fixture lifecycle

The first paired run reached the A/B evidence, then PostgreSQL correctly
rejected deleting owned books because book_members retains RESTRICT-protected
history. Do not remove members or weaken that invariant to clean a test.
Supersede physical-deletion cleanup: run the unchanged 100k/1024 comparison
as the final database-consuming foundation workflow step, after all shared
runtime and Line A checks and before the passive coverage collector.
The ordinary scheduled_release_pg invocation excludes only the exact scale
case; the final step executes it exactly once under a CI-only attestation and
requires both real output markers. Disable the four exact policies and retire
their fixture slots, preserve all 100k books and owner memberships and all
1024 Off settings until GitHub destroys the disposable service. Verify counts
and no live fixture slot. No production table or FK changes.

Required CI uses the reviewed Docker Official Images ECR PostgreSQL location.
Manual wrappers retain their existing image source; the parity assertion
permits only that explicit image line difference in addition to preflight,
not missing steps, services, tests or weaker guards.
