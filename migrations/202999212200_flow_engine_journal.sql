-- FLOW-ENGINE additive shadow journal. No reader/session/account IDs or bearer tags.
-- Legacy hourly reports and their 181-day retention are untouched.
CREATE TABLE public.flow_engine_capacity (
    shard smallint PRIMARY KEY CHECK (shard BETWEEN 0 AND 15),
    live_cards bigint NOT NULL DEFAULT 0 CHECK (live_cards BETWEEN 0 AND 6250),
    pending_receipts bigint NOT NULL DEFAULT 0 CHECK (pending_receipts BETWEEN 0 AND 4096)
);
INSERT INTO public.flow_engine_capacity(shard)
SELECT s FROM generate_series(0,15) s;

CREATE TABLE public.flow_engine_pages (
    digest bytea PRIMARY KEY CHECK (octet_length(digest)=32),
    shard smallint NOT NULL REFERENCES public.flow_engine_capacity(shard),
    key_id bigint NOT NULL CHECK (key_id BETWEEN 1 AND 4294967295),
    nonce bytea NOT NULL CHECK (octet_length(nonce)=32),
    manifest bytea NOT NULL CHECK (octet_length(manifest) BETWEEN 11 AND 3202),
    cards smallint NOT NULL CHECK (cards BETWEEN 1 AND 128),
    issued_ms bigint NOT NULL CHECK (issued_ms>=0),
    expires_ms bigint NOT NULL CHECK (expires_ms=issued_ms+900000),
    opportunities_applied boolean NOT NULL DEFAULT false,
    last_ordinal smallint NOT NULL DEFAULT 0 CHECK (last_ordinal BETWEEN 0 AND 3*cards),
    pending_count smallint NOT NULL DEFAULT 0 CHECK (pending_count BETWEEN 0 AND last_ordinal),
    rendered bytea NOT NULL DEFAULT decode(repeat('00',16),'hex') CHECK (octet_length(rendered)=16),
    viewed bytea NOT NULL DEFAULT decode(repeat('00',16),'hex') CHECK (octet_length(viewed)=16),
    clicked bytea NOT NULL DEFAULT decode(repeat('00',16),'hex') CHECK (octet_length(clicked)=16),
    CHECK (shard=get_byte(digest,0)%16)
);
CREATE INDEX flow_engine_expiry ON public.flow_engine_pages(expires_ms,digest);
CREATE INDEX flow_engine_projection ON public.flow_engine_pages(issued_ms,digest)
    WHERE NOT opportunities_applied OR pending_count>0;

CREATE TABLE public.flow_engine_receipts (
    page bytea NOT NULL REFERENCES public.flow_engine_pages(digest),
    sequence smallint NOT NULL CHECK (sequence BETWEEN 1 AND 384),
    ordinal smallint NOT NULL CHECK (ordinal BETWEEN 1 AND 384),
    request_digest bytea NOT NULL CHECK (octet_length(request_digest)=32),
    accepted_ms bigint NOT NULL CHECK (accepted_ms>=0),
    rendered bytea NOT NULL CHECK (octet_length(rendered)=16),
    viewed bytea NOT NULL CHECK (octet_length(viewed)=16),
    clicked bytea NOT NULL CHECK (octet_length(clicked)=16),
    applied boolean NOT NULL DEFAULT false,
    PRIMARY KEY(page,sequence),
    UNIQUE(page,ordinal)
);
CREATE INDEX flow_engine_pending_receipts ON public.flow_engine_receipts(page,ordinal)
    WHERE NOT applied;

CREATE TABLE public.flow_engine_hourly (
    bucket_ms bigint NOT NULL CHECK (bucket_ms>=0 AND bucket_ms%3600000=0),
    book_id bigint NOT NULL CHECK (book_id>0),
    surface text NOT NULL CHECK (surface IN ('home','catalog','search','book_detail','reader_end')),
    campaign_id bigint NOT NULL CHECK (campaign_id>=0),
    slot text NOT NULL CHECK (slot IN ('','home_promo_strip','home_featured','book_detail_related','chapter_end_free')),
    opportunities bigint NOT NULL DEFAULT 0 CHECK (opportunities>=0),
    rendered bigint NOT NULL DEFAULT 0 CHECK (rendered BETWEEN 0 AND opportunities),
    views bigint NOT NULL DEFAULT 0 CHECK (views BETWEEN 0 AND rendered),
    clicks bigint NOT NULL DEFAULT 0 CHECK (clicks BETWEEN 0 AND rendered),
    expired_unobserved bigint NOT NULL DEFAULT 0 CHECK (expired_unobserved BETWEEN 0 AND opportunities),
    duplicate_bits bigint NOT NULL DEFAULT 0 CHECK (duplicate_bits>=0),
    PRIMARY KEY(bucket_ms,book_id,surface,campaign_id,slot),
    CHECK ((campaign_id=0 AND slot='') OR (campaign_id>0 AND slot<>''))
);
CREATE INDEX flow_engine_book_hour ON public.flow_engine_hourly(book_id,bucket_ms);
CREATE INDEX flow_engine_campaign_hour ON public.flow_engine_hourly(campaign_id,bucket_ms)
    WHERE campaign_id>0;

-- Immutable witness and receipt evidence; only worker progress may advance.
CREATE FUNCTION public.flow_engine_page_guard() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE i integer;
BEGIN
    IF (NEW.digest,NEW.shard,NEW.key_id,NEW.nonce,NEW.manifest,NEW.cards,NEW.issued_ms,NEW.expires_ms)
       IS DISTINCT FROM
       (OLD.digest,OLD.shard,OLD.key_id,OLD.nonce,OLD.manifest,OLD.cards,OLD.issued_ms,OLD.expires_ms)
       OR NEW.last_ordinal<OLD.last_ordinal
       OR (OLD.opportunities_applied AND NOT NEW.opportunities_applied) THEN
        RAISE EXCEPTION 'immutable flow page' USING ERRCODE='23514';
    END IF;
    FOR i IN 0..15 LOOP
        IF (get_byte(OLD.rendered,i) & ~get_byte(NEW.rendered,i))<>0
           OR (get_byte(OLD.viewed,i) & ~get_byte(NEW.viewed,i))<>0
           OR (get_byte(OLD.clicked,i) & ~get_byte(NEW.clicked,i))<>0
           OR ((get_byte(NEW.viewed,i) | get_byte(NEW.clicked,i)) & ~get_byte(NEW.rendered,i))<>0 THEN
            RAISE EXCEPTION 'invalid flow page progression' USING ERRCODE='23514';
        END IF;
    END LOOP;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_engine_page_immutable BEFORE UPDATE ON public.flow_engine_pages
    FOR EACH ROW EXECUTE FUNCTION public.flow_engine_page_guard();

CREATE FUNCTION public.flow_engine_receipt_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.page,NEW.sequence,NEW.ordinal,NEW.request_digest,NEW.accepted_ms,NEW.rendered,NEW.viewed,NEW.clicked)
       IS DISTINCT FROM
       (OLD.page,OLD.sequence,OLD.ordinal,OLD.request_digest,OLD.accepted_ms,OLD.rendered,OLD.viewed,OLD.clicked)
       OR (OLD.applied AND NOT NEW.applied) THEN
        RAISE EXCEPTION 'immutable flow receipt' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_engine_receipt_immutable BEFORE UPDATE ON public.flow_engine_receipts
    FOR EACH ROW EXECUTE FUNCTION public.flow_engine_receipt_guard();
