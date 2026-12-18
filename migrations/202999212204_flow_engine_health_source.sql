-- Preserve the existing epoch fence and distinguish its measurement authority.
-- All installed epochs predate standalone collection; none certify COMPACT.
ALTER TABLE public.flow_observation_epochs
    ADD COLUMN compact_mode boolean NOT NULL DEFAULT false;
CREATE INDEX flow_observation_epoch_source_window
    ON public.flow_observation_epochs(compact_mode,started_ms,confirmed_ms);
