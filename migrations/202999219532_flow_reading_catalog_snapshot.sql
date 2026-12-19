-- F-12 / S046. Four bounded catalogue snapshots, never a request-time
-- scan. This index covers only the new sparse period table.
CREATE INDEX flow_reading_period_snapshot_idx
    ON public.flow_reading_period(days,until_day,book_id);

CREATE TABLE public.flow_reading_catalog_snapshot (
    days smallint PRIMARY KEY CHECK (days IN (1,7,30,90)),
    until_day bigint NOT NULL CHECK (until_day>0),
    captured_at bigint NOT NULL CHECK (captured_at>0),
    eligible_books bigint CHECK (eligible_books>=0),
    current_books bigint CHECK (current_books>=0),
    previous_only_books bigint CHECK (previous_only_books>=0),
    unknown_books bigint CHECK (unknown_books>=0),
    visible bigint CHECK (visible>0),
    active bigint CHECK (active BETWEEN 0 AND visible),
    guest_visible bigint CHECK (guest_visible BETWEEN 0 AND visible),
    ambiguous bigint CHECK (ambiguous BETWEEN 0 AND visible),
    previous_visible bigint CHECK (previous_visible>0),
    pending boolean NOT NULL,
    CHECK ((current_books IS NULL)=(previous_only_books IS NULL)),
    CHECK (unknown_books IS NULL OR
        (eligible_books IS NOT NULL AND current_books IS NOT NULL
         AND eligible_books=current_books+previous_only_books+unknown_books))
);
