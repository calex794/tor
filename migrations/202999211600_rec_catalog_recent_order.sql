-- HOME-PERF: preserve the existing actor/tier/Hide query, support its order.
-- Transactional index build: plan a bounded maintenance window on live data.
CREATE INDEX books_rec_catalog_recent_order_idx
    ON public.books(created_at DESC,id DESC)
    WHERE visibility='public' AND visibility_status='active'
      AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted;
