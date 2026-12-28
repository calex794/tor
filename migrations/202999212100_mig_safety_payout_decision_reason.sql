-- MIG-SAFETY-02: make the terminal payout decision reason mandatory.
-- The existing s039_payout_decision_shape CHECK accepts UNKNOWN when
-- char_length(decision_reason) is NULL. Keep all existing constraints and
-- immutable history; only close this NULL gap. Existing invalid rows must
-- block this migration, not be silently repaired with an invented reason.
ALTER TABLE public.finance_creator_payout_requests
    ADD CONSTRAINT mig_safety_payout_terminal_reason
    CHECK (state = 'pending' OR decision_reason IS NOT NULL);
