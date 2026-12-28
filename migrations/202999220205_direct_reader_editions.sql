-- #204. A library settlement still names its original paid version. A separate
-- append-only chain determines which ONE edition may be read. An older link is
-- historical evidence, never authority to choose that edition again.
CREATE TABLE public.chapter_purchase_editions (
    purchase_id bigint NOT NULL,
    user_id bigint NOT NULL,
    chapter_id bigint NOT NULL,
    original_version_id bigint NOT NULL,
    version_id bigint NOT NULL,
    previous_version_id bigint,
    selected_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (purchase_id,user_id,chapter_id,version_id),
    UNIQUE (purchase_id,version_id),
    UNIQUE NULLS NOT DISTINCT (purchase_id,previous_version_id),
    FOREIGN KEY (purchase_id,user_id,chapter_id,original_version_id)
        REFERENCES public.chapter_purchase_facts(id,user_id,chapter_id,version_id) ON DELETE RESTRICT,
    FOREIGN KEY (chapter_id,version_id)
        REFERENCES public.chapter_versions(chapter_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (purchase_id,previous_version_id)
        REFERENCES public.chapter_purchase_editions(purchase_id,version_id) ON DELETE RESTRICT,
    CHECK ((previous_version_id IS NULL) = (version_id = original_version_id))
);
CREATE INDEX purchase_editions_retained ON public.chapter_purchase_editions(chapter_id,version_id);

-- Prevent a concurrent checkout falling between the seed and trigger.
LOCK TABLE public.chapter_purchase_facts IN SHARE ROW EXCLUSIVE MODE;
INSERT INTO public.chapter_purchase_editions
    (purchase_id,user_id,chapter_id,original_version_id,version_id,selected_at)
SELECT id,user_id,chapter_id,version_id,version_id,acquired_at FROM public.chapter_purchase_facts;

CREATE FUNCTION public.install_original_purchase_edition() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    INSERT INTO public.chapter_purchase_editions
        (purchase_id,user_id,chapter_id,original_version_id,version_id,selected_at)
    VALUES (NEW.id,NEW.user_id,NEW.chapter_id,NEW.version_id,NEW.version_id,NEW.acquired_at);
    RETURN NEW;
END $$;
CREATE TRIGGER purchase_initial_edition AFTER INSERT ON public.chapter_purchase_facts
    FOR EACH ROW EXECUTE FUNCTION public.install_original_purchase_edition();

CREATE TRIGGER purchase_editions_immutable BEFORE UPDATE OR DELETE ON public.chapter_purchase_editions
    FOR EACH ROW EXECUTE FUNCTION public.reject_purchase_history_mutation();
CREATE TRIGGER purchase_editions_no_truncate BEFORE TRUNCATE ON public.chapter_purchase_editions
    FOR EACH STATEMENT EXECUTE FUNCTION public.reject_purchase_history_mutation();
CREATE TRIGGER d001_single_admission_guard BEFORE INSERT ON public.chapter_purchase_editions
    FOR EACH ROW EXECUTE FUNCTION public.d001_guard_single_version_admission('version_id');

-- A scalar subquery preserves the underlying purchase row for FOR UPDATE.
-- No fallback to a publication or even to V1 if the chain is incomplete.
CREATE VIEW public.tor_reader_purchases AS
SELECT p.id,p.user_id,p.chapter_id,p.version_id AS original_version_id,
       (SELECT e.version_id FROM public.chapter_purchase_editions e
         WHERE e.purchase_id=p.id
           AND NOT EXISTS (SELECT 1 FROM public.chapter_purchase_editions next
                            WHERE next.purchase_id=e.purchase_id
                              AND next.previous_version_id=e.version_id)) AS version_id
FROM public.chapter_purchase_facts p;

-- A cursor belongs to an edition, the first issuance to the entire purchase.
-- Existing V1 rows are already covered by the original edition above.
ALTER TABLE public.reader_purchased_positions
    DROP CONSTRAINT reader_purchased_positions_purchase_id_user_id_chapter_id__fkey,
    ADD FOREIGN KEY (purchase_id,user_id,chapter_id,version_id)
        REFERENCES public.chapter_purchase_editions(purchase_id,user_id,chapter_id,version_id)
        ON DELETE RESTRICT;
ALTER TABLE public.chapter_purchase_first_exposures
    DROP CONSTRAINT chapter_purchase_first_exposu_purchase_id_user_id_chapter__fkey,
    ADD FOREIGN KEY (purchase_id,user_id,chapter_id,version_id)
        REFERENCES public.chapter_purchase_editions(purchase_id,user_id,chapter_id,version_id)
        ON DELETE RESTRICT;

-- Preserve the existing two-column CAS key, including older binaries during
-- migration. Under the purchase lock, atomically archive a previous cursor
-- only AFTER an actual selection. No cursor is fabricated for unopened text.
CREATE TABLE public.reader_prior_purchased_positions (
    LIKE public.reader_purchased_positions INCLUDING CONSTRAINTS,
    PRIMARY KEY (user_id,purchase_id,version_id),
    FOREIGN KEY (purchase_id,user_id,chapter_id,version_id)
        REFERENCES public.chapter_purchase_editions(purchase_id,user_id,chapter_id,version_id)
        ON DELETE RESTRICT
);
CREATE TRIGGER previous_positions_immutable
    BEFORE UPDATE OR DELETE ON public.reader_prior_purchased_positions
    FOR EACH ROW EXECUTE FUNCTION public.reject_purchase_history_mutation();
CREATE FUNCTION public.archive_previous_purchase_position() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    WITH prior AS (
        DELETE FROM public.reader_purchased_positions
        WHERE purchase_id=NEW.purchase_id AND user_id=NEW.user_id
          AND chapter_id=NEW.chapter_id AND version_id=NEW.previous_version_id
        RETURNING user_id,purchase_id,chapter_id,version_id,block_index,char_offset,revision,updated_at
    )
    INSERT INTO public.reader_prior_purchased_positions
        (user_id,purchase_id,chapter_id,version_id,block_index,char_offset,revision,updated_at)
    SELECT user_id,purchase_id,chapter_id,version_id,block_index,char_offset,revision,updated_at FROM prior;
    RETURN NEW;
END $$;
CREATE TRIGGER archive_previous_purchase_position
    AFTER INSERT ON public.chapter_purchase_editions
    FOR EACH ROW WHEN (NEW.previous_version_id IS NOT NULL)
    EXECUTE FUNCTION public.archive_previous_purchase_position();

-- Preserve S020 live-age, moderation, revocation and pinned visibility rules.
CREATE OR REPLACE FUNCTION tor_purchase_version_readable(
    actor_id BIGINT, target_purchase BIGINT, target_chapter BIGINT, target_version BIGINT
) RETURNS BOOLEAN LANGUAGE SQL STABLE SECURITY INVOKER
SET search_path = pg_catalog, public AS $$
    SELECT EXISTS (
        SELECT 1
        FROM public.tor_reader_purchases AS purchased
        JOIN public.library_purchased_chapters AS owned
          ON owned.purchase_id = purchased.id
         AND owned.user_id = purchased.user_id
         AND owned.chapter_id = purchased.chapter_id
         AND owned.active_version_id = purchased.original_version_id
        JOIN public.users AS viewer ON viewer.id=purchased.user_id AND viewer.account_state='active'
        JOIN public.chapters AS chapter ON chapter.id = purchased.chapter_id
        JOIN public.books AS book ON book.id = chapter.book_id
        LEFT JOIN public.chapter_purchase_revocations AS revoked
          ON revoked.purchase_id = purchased.id
        WHERE purchased.id = target_purchase
          AND purchased.user_id = actor_id
          AND purchased.chapter_id = target_chapter
          AND purchased.version_id = target_version
          AND revoked.purchase_id IS NULL
          AND NOT book.admin_hold AND NOT book.is_deleted
          -- NEwBOO: 'blocked' is a hard denial, whereas hidden/pending_deletion
          -- preserve already purchased pinned editions until actual deletion.
          AND book.visibility_status<>'blocked'
          AND (
              book.access_level='basic'
              OR (book.access_level='adult' AND viewer.adult_enabled)
              OR (
                  book.access_level='pro_adult'
                  AND EXISTS (
                      SELECT 1 FROM public.user_level_grants AS age_grant
                      WHERE age_grant.user_id=viewer.id
                        AND age_grant.level='pro_adult' AND age_grant.is_active
                  )
              )
          )
          AND NOT chapter.admin_hold AND NOT chapter.is_deleted
    );
$$;

-- Never offer a draft, a scheduled or package-only edition, a rollback, or
-- an edition without its exact encrypted object and immutable B manifest.
CREATE VIEW public.tor_direct_edition_offers AS
SELECT p.id AS purchase_id,p.user_id,p.chapter_id,p.original_version_id,
       p.version_id AS previous_version_id,v.id AS version_id,v.version_no
FROM public.tor_reader_purchases p
JOIN public.chapter_versions old ON old.chapter_id=p.chapter_id AND old.id=p.version_id
JOIN public.chapters c ON c.id=p.chapter_id
JOIN public.books b ON b.id=c.book_id
JOIN public.chapter_publications head ON head.chapter_id=c.id
JOIN public.chapter_versions v ON v.chapter_id=c.id AND v.id=head.version_id
JOIN public.storage_objects o ON o.id=v.storage_object_id
JOIN public.chapter_encrypted_release_events r
  ON r.chapter_id=c.id AND r.version_id=v.id AND r.storage_object_id=o.id
JOIN public.chapter_reader_manifests m
  ON m.chapter_id=c.id AND m.version_id=v.id AND m.storage_object_id=o.id
 AND m.parser_schema=1 AND m.content_sha256=o.plaintext_sha256
WHERE v.version_no>old.version_no
  AND public.tor_purchase_version_readable(p.user_id,p.id,p.chapter_id,p.version_id)
  AND b.visibility='public' AND b.visibility_status='active'
  AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
  AND c.visibility='public' AND c.access_level='paid' AND c.price_amount>0
  AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
  AND NOT public.tor_package_chapter_locked(b.package_only_layer_id,b.package_only_until,
                                           b.package_only_days,c.registered_at)
  AND o.object_kind='chapter' AND o.codec='gzip' AND o.state='attached'
  AND NOT EXISTS (
      SELECT 1 FROM public.chapter_version_assets a
      LEFT JOIN public.storage_objects image ON image.id=a.storage_object_id
        AND image.state='attached' AND image.object_kind='chapter_asset' AND image.codec='none'
        AND image.object_aad=convert_to(concat('tor.encrypted.asset.v1',chr(10),a.chapter_id,
            chr(10),a.version_id,chr(10),image.id,chr(10),encode(image.plaintext_sha256,'hex'),
            chr(10)),'UTF8')
      WHERE a.chapter_id=c.id AND a.version_id=v.id AND image.id IS NULL
  )
  AND o.verified_at IS NOT NULL AND o.plaintext_sha256=v.content_sha256
  AND o.object_aad=convert_to(concat('tor.encrypted.chapter.v1',chr(10),c.id,chr(10),
      v.id,chr(10),o.id,chr(10),encode(o.plaintext_sha256,'hex'),chr(10)),'UTF8');

CREATE FUNCTION public.guard_direct_edition_choice() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    -- Same serialization point as C-06, reading CAS and refund/revocation.
    PERFORM 1 FROM public.chapter_purchase_facts p
     WHERE p.id=NEW.purchase_id AND p.user_id=NEW.user_id AND p.chapter_id=NEW.chapter_id
       AND p.version_id=NEW.original_version_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'purchase mismatch' USING ERRCODE='23514';
    END IF;
    PERFORM 1 FROM public.chapter_publications h
    JOIN public.chapters c ON c.id=h.chapter_id
    JOIN public.books b ON b.id=c.book_id
    JOIN public.users u ON u.id=NEW.user_id
    JOIN public.chapter_versions v ON v.chapter_id=c.id AND v.id=h.version_id
    JOIN public.storage_objects o ON o.id=v.storage_object_id
    WHERE h.chapter_id=NEW.chapter_id AND h.version_id=NEW.version_id
    FOR SHARE OF h,c,b,u,v,o;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'publication changed' USING ERRCODE='23514';
    END IF;
    -- Fresh snapshot after waits. The client can only confirm the current
    -- offer, never substitute a different version or accept a later release.
    IF NOT EXISTS (SELECT 1 FROM public.tor_direct_edition_offers offer
        WHERE offer.purchase_id=NEW.purchase_id AND offer.user_id=NEW.user_id
          AND offer.chapter_id=NEW.chapter_id AND offer.version_id=NEW.version_id
          AND offer.previous_version_id=NEW.previous_version_id) THEN
        RAISE EXCEPTION 'edition offer changed' USING ERRCODE='23514';
    END IF;
    NEW.selected_at := clock_timestamp();
    RETURN NEW;
END $$;
CREATE TRIGGER check_direct_edition BEFORE INSERT ON public.chapter_purchase_editions
    FOR EACH ROW WHEN (NEW.previous_version_id IS NOT NULL)
    EXECUTE FUNCTION public.guard_direct_edition_choice();

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        GRANT SELECT,INSERT ON public.chapter_purchase_editions,public.reader_prior_purchased_positions TO tor_app;
        GRANT SELECT ON public.tor_reader_purchases,public.tor_direct_edition_offers TO tor_app;
    END IF;
END $$;

-- D-001 retains the acquired and subsequently confirmed materializations.
CREATE OR REPLACE VIEW d001_chapter_materialization_roles AS
SELECT identity.chapter_id,
       identity.version_id,
       identity.is_published_head,
       identity.is_author_working,
       identity.is_pending_schedule,
       identity.has_direct_purchase,
       identity.has_saved_free,
       identity.has_layer_free_archive,
       (
           identity.is_published_head
           OR identity.has_direct_purchase
           OR identity.has_saved_free
           OR identity.has_layer_free_archive
       ) AS is_reader_retained,
       (
           identity.is_published_head
           OR identity.is_author_working
           OR identity.is_pending_schedule
           OR identity.has_direct_purchase
           OR identity.has_saved_free
           OR identity.has_layer_free_archive
           OR anchors.has_discussion_anchor
           OR anchors.has_text_issue_anchor
           OR identity.has_opened_free
       ) AS is_logically_retained,
       anchors.has_discussion_anchor,
       anchors.has_text_issue_anchor,
       anchors.has_cursor_reference,
       anchors.has_idempotency_reference,
       anchors.has_first_release_fact,
       identity.has_opened_free
FROM (
    SELECT v.chapter_id,
           v.id AS version_id,
           COALESCE(p.version_id = v.id, FALSE) AS is_published_head,
           COALESCE(d.version_id = v.id, FALSE) AS is_author_working,
           COALESCE(
               scheduled.version_id = v.id
               AND scheduled.status IN ('pending', 'claimed'),
               FALSE
           ) AS is_pending_schedule,
           EXISTS (
               SELECT 1 FROM chapter_purchase_editions purchased
               WHERE purchased.chapter_id = v.chapter_id
                 AND purchased.version_id = v.id
           ) AS has_direct_purchase,
           EXISTS (
               SELECT 1 FROM reader_saved_free_chapters saved
               WHERE saved.chapter_id = v.chapter_id
                 AND saved.version_id = v.id
           ) AS has_saved_free,
           EXISTS (
               SELECT 1 FROM book_layer_free_archive_versions archived
               WHERE archived.chapter_id = v.chapter_id
                 AND archived.version_id = v.id
           ) AS has_layer_free_archive,
           EXISTS (
               SELECT 1 FROM reader_free_opened_editions opened
               WHERE opened.chapter_id=v.chapter_id AND opened.version_id=v.id
           ) AS has_opened_free
    FROM chapter_versions v
    LEFT JOIN chapter_publications p ON p.chapter_id = v.chapter_id
    LEFT JOIN chapter_working_drafts d ON d.chapter_id = v.chapter_id
    LEFT JOIN chapter_scheduled_releases scheduled
      ON scheduled.chapter_id = v.chapter_id
) identity
JOIN d001_chapter_historical_anchors anchors
  ON anchors.chapter_id=identity.chapter_id
 AND anchors.version_id=identity.version_id;


COMMENT ON VIEW d001_chapter_materialization_roles IS
    'D-001: current, working, schedule, reader pins, versioned first opens and historical anchors are logical retention proofs. This is NOT an ACL or physical S3 deletion authorization.';
