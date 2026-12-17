-- FLOW shadow parity: bounded correlation of independent random proof digests.
-- No account, session, browser identifier, IP, URL or bearer proof.
-- Links disappear with the compact page; only grouped diagnostic counts survive.
CREATE TABLE public.flow_engine_shadow_links (
    page bytea NOT NULL REFERENCES public.flow_engine_pages(digest) ON DELETE CASCADE,
    ordinal smallint NOT NULL CHECK (ordinal BETWEEN 0 AND 127),
    legacy_digest bytea NOT NULL UNIQUE CHECK (octet_length(legacy_digest)=32),
    book_id bigint NOT NULL CHECK (book_id>0),
    surface text NOT NULL CHECK (surface IN ('home','catalog','search','book_detail','reader_end')),
    campaign_id bigint NOT NULL CHECK (campaign_id>=0),
    campaign_revision bigint NOT NULL CHECK (campaign_revision>=0),
    slot text NOT NULL CHECK (slot IN ('','home_promo_strip','home_featured','book_detail_related','chapter_end_free')),
    legacy_bucket_ms bigint CHECK (legacy_bucket_ms>=0 AND legacy_bucket_ms%3600000=0),
    legacy_mask smallint CHECK (legacy_mask IN (0,1,3,5,7)),
    PRIMARY KEY(page,ordinal),
    CHECK ((legacy_bucket_ms IS NULL)=(legacy_mask IS NULL)),
    CHECK ((campaign_id=0 AND campaign_revision=0 AND slot='') OR (campaign_id>0 AND slot<>''))
);
CREATE INDEX flow_engine_shadow_book ON public.flow_engine_shadow_links(book_id,page);

CREATE TABLE public.flow_engine_shadow_hourly (
    bucket_ms bigint NOT NULL CHECK (bucket_ms>=0 AND bucket_ms%3600000=0),
    book_id bigint NOT NULL CHECK (book_id>0),
    surface text NOT NULL CHECK (surface IN ('home','catalog','search','book_detail','reader_end')),
    campaign_id bigint NOT NULL CHECK (campaign_id>=0),
    slot text NOT NULL CHECK (slot IN ('','home_promo_strip','home_featured','book_detail_related','chapter_end_free')),
    selected bigint NOT NULL CHECK (selected>=0),
    matched bigint NOT NULL CHECK (matched>=0),
    missing bigint NOT NULL CHECK (missing>=0),
    boundary bigint NOT NULL CHECK (boundary>=0),
    mismatched bigint NOT NULL CHECK (mismatched BETWEEN 0 AND matched),
    legacy_rendered bigint NOT NULL CHECK (legacy_rendered BETWEEN 0 AND matched),
    legacy_views bigint NOT NULL CHECK (legacy_views BETWEEN 0 AND legacy_rendered),
    legacy_clicks bigint NOT NULL CHECK (legacy_clicks BETWEEN 0 AND legacy_rendered),
    compact_rendered bigint NOT NULL CHECK (compact_rendered BETWEEN 0 AND matched),
    compact_views bigint NOT NULL CHECK (compact_views BETWEEN 0 AND compact_rendered),
    compact_clicks bigint NOT NULL CHECK (compact_clicks BETWEEN 0 AND compact_rendered),
    PRIMARY KEY(bucket_ms,book_id,surface,campaign_id,slot),
    CHECK (selected=matched+missing+boundary),
    CHECK ((campaign_id=0 AND slot='') OR (campaign_id>0 AND slot<>''))
);

-- Capture final legacy bits from the actual expiry deletion, in its commit.
-- One statement-level hook per deletion batch, no changes to legacy admission
-- or report counts. If the compact finalizer already holds a link, skip it:
-- that occurrence is explicitly missing, never certified equal.
CREATE FUNCTION public.flow_engine_capture_legacy_expiry() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.flow_engine_shadow_links) THEN
        RETURN NULL;
    END IF;
    WITH locked AS MATERIALIZED (
        SELECT l.page,l.ordinal,
               (extract(epoch FROM o.bucket)*1000)::bigint AS bucket_ms,
               (o.rendered::integer+2*o.viewed::integer+4*o.clicked::integer)::smallint AS mask
        FROM removed_legacy_proofs o
        JOIN public.flow_engine_shadow_links l ON l.legacy_digest=o.digest
        WHERE l.legacy_mask IS NULL AND o.expires_at<=clock_timestamp()
          AND (l.book_id,l.surface,l.campaign_id,l.campaign_revision,l.slot)=
              (o.book_id,o.surface,o.campaign_id,o.campaign_revision,o.slot)
        ORDER BY l.page,l.ordinal FOR UPDATE OF l SKIP LOCKED
    )
    UPDATE public.flow_engine_shadow_links l SET legacy_bucket_ms=x.bucket_ms,legacy_mask=x.mask
    FROM locked x WHERE (l.page,l.ordinal)=(x.page,x.ordinal);
    RETURN NULL;
END $$;
CREATE TRIGGER flow_engine_capture_legacy_expiry
    AFTER DELETE ON public.flow_observation_proofs
    REFERENCING OLD TABLE AS removed_legacy_proofs
    FOR EACH STATEMENT EXECUTE FUNCTION public.flow_engine_capture_legacy_expiry();
