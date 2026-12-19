-- F-12 / S046. Reuse the closed session as a durable, TTL-bound job.
-- No extra write, table scan or lookup during reader requests.
ALTER TABLE public.flow_reading_sessions ADD COLUMN quality_pending boolean NOT NULL DEFAULT false;
CREATE INDEX flow_reading_quality_pending ON public.flow_reading_sessions(closed_at,sid)
    WHERE closed_at IS NOT NULL AND quality_pending;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        GRANT UPDATE (quality_pending) ON public.flow_reading_sessions TO tor_app;
    END IF;
END $$;

-- Distinct UTC clocks. This audit remains on closure day, like the source.
-- Attributed durations below belong to observation hours/days instead.
ALTER TABLE public.flow_reading_daily
    ADD COLUMN quality_processed bigint NOT NULL DEFAULT 0 CHECK (quality_processed>=0),
    ADD COLUMN quality_gaps bigint NOT NULL DEFAULT 0 CHECK (quality_gaps>=0);

-- Unit = one 30-second slot. A zero key means the parent total. Never
-- add different levels together. Unresolved slots stay at their parent.
CREATE TABLE public.flow_reading_duration (
    grain smallint NOT NULL CHECK (grain IN (1,24)),
    hour_utc bigint NOT NULL CHECK (hour_utc>=0 AND hour_utc%grain=0),
    book_id bigint NOT NULL CHECK (book_id>=0),
    chapter_id bigint NOT NULL CHECK (chapter_id>=0 AND (book_id>0 OR chapter_id=0)),
    edition bigint NOT NULL CHECK (edition>=0 AND (chapter_id>0 OR edition=0)),
    guest boolean NOT NULL,
    visible bigint NOT NULL CHECK (visible>0),
    active bigint NOT NULL CHECK (active BETWEEN 0 AND visible),
    ambiguous bigint NOT NULL CHECK (ambiguous BETWEEN 0 AND visible),
    ambiguous_active bigint NOT NULL CHECK (ambiguous_active BETWEEN 0 AND least(active,ambiguous)),
    updated_at bigint NOT NULL CHECK (updated_at>=0),
    PRIMARY KEY (book_id,chapter_id,edition,grain,hour_utc,guest)
);
CREATE INDEX flow_reading_duration_ttl ON public.flow_reading_duration(grain,hour_utc);

-- Only books with measured slots enter the keyed period materialization.
CREATE TABLE public.flow_reading_refresh (
    book_id bigint PRIMARY KEY CHECK (book_id>0),
    due_day bigint NOT NULL
);
CREATE INDEX flow_reading_refresh_due ON public.flow_reading_refresh(due_day,book_id);
CREATE TABLE public.flow_reading_period (
    days smallint NOT NULL CHECK (days IN (1,7,30,90)),
    book_id bigint NOT NULL CHECK (book_id>0),
    until_day bigint NOT NULL,
    -- NULL means no measured current time; retain a known previous period.
    -- Do not convert an unobserved book to an exact zero.
    visible bigint CHECK (visible>0),
    active bigint CHECK (active BETWEEN 0 AND visible),
    guest_visible bigint CHECK (guest_visible BETWEEN 0 AND visible),
    ambiguous bigint CHECK (ambiguous BETWEEN 0 AND visible),
    previous_visible bigint CHECK (previous_visible>0),
    updated_at bigint NOT NULL,
    PRIMARY KEY (days,book_id),
    CHECK (
        (visible IS NOT NULL AND active IS NOT NULL AND guest_visible IS NOT NULL AND ambiguous IS NOT NULL)
        OR (visible IS NULL AND active IS NULL AND guest_visible IS NULL AND ambiguous IS NULL
            AND previous_visible IS NOT NULL)
    )
);
CREATE INDEX flow_reading_period_rank ON public.flow_reading_period(days,until_day,visible DESC,book_id DESC)
    WHERE visible>0;
