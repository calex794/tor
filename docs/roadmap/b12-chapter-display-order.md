# B-12 / ORDER-01: chapter order without renumbering

Tracking: #1522. Initial branch is not a feature release. The reader/author APIs and all writes remain unchanged until the scoped transaction and regression tests land.

## Preserve the chapter number

`chapter_no` stays the canonical author-supplied number. It is not replaced when a chapter is moved. Its uniqueness covers archived/deleted chapters, and append allocation uses the highest number even if that chapter is no longer visible. Keep ChapterId, VersionId, URL, source object, offers and purchases, comments, progress, timestamps and published state untouched. Guest ranges, paid ranges and SEO eligibility continue to use the canonical number; a move changes navigation order, not eligibility. Expose a distinct position label in preview, not a renumbered chapter title.

The opened main paths are book author pages (`books/.../postgres/owned_chapter_pages.rs`), reader TOC (`reading/.../postgres/toc_window.rs`), paid entitlement TOC (`commerce/.../entitlements/toc_window.rs`), and Layer TOC (`commerce/.../layer_entitlements/toc.rs`). All page with `(chapter_no,id)` today. Audit the separate library TOC, next/previous, reader start/resume, feeds and report exports before selecting a specific read path. Only change ordering, not each path's visibility or entitlement filter.

## First slice

- Stable default rank is canonical number × 2³². A Book's explicit rank lives separately; unmodified chapters need no backfill. The next canonical slot is the append ceiling, so ordinary append remains last even when prior chapters were moved to the end. Include archived numbers in the high-water mark.
- Preview a bounded Book-local range and expected TOC revision. Apply only with CSRF, live association, current revision and Book row lock in the same transaction. Use immutable IDs for the moving selection and destination. Query adjacent ranks after excluding the selected group, including any reserved ranks the equation must not overwrite.
- Allocate at most 100 sparse ranks; exhaustion refuses the write without renumbering. A bounded rebalance and audited rollback are separate from a single move. A moved chapter keeps its canonical number and its version pointers.
- Keyset cursors must carry or resolve position for the same Book revision. Stale cursors restart at the current revision; legacy cursors continue working on unmoved Books. Indexed reads stay bounded at 500 and 100,000 chapters. No whole-book browser payload.
- Before enabling a write path, prove an atomic move races safely with append/publication, before/after rights and SEO are identical, pinned paid V1 remains open from the same URL, and authorized TOCs plus next/previous agree without appearing as a new release. No working VPS or site activity.

## Continuation and frozen archives

Public, direct-purchase and active Layer continuation tokens bind the Book display revision while keeping canonical chapter number and ID. Revision-zero Books retain their old cursor syntax. A stale public token restarts around the same current chapter; private active readers stop pagination and prompt a reload without issuing a new chapter grant.

The saved FREE archive routes require ordinary deletion and an independently kept exact pin. Order changes are fenced out during pending and ordinary deletion, so the single archived order is immutable while its legacy cursors are live. A lifted archival state invalidates the archive endpoint itself. The saved FREE pin and ChapterVersionId never depend on the position.
