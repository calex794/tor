-- HOME-04B / F+I: an optional nonfinancial goal, never a purchase or billable cap.
-- Existing campaigns stay neutral. The existing live admin/revision guard covers
-- this field on INSERT/UPDATE; normalized command hashes include it when present.
ALTER TABLE editorial_campaigns ADD COLUMN daily_view_target bigint;
ALTER TABLE editorial_campaigns ADD CONSTRAINT editorial_daily_view_target_check
    CHECK (daily_view_target IS NULL OR
           (slot='home_promo_strip' AND daily_view_target>0));
