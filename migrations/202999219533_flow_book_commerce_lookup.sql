-- D-owned bounded per-book posting lookup; no new financial truth.
-- Plan the ordinary index build before a busy production migration.
CREATE INDEX finance_chapter_postings_book_period
    ON public.finance_chapter_postings(book_id,created_at,purchase_id);
