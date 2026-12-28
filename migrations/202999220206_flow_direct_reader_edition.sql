-- #204. Only source 2 changes. Recheck the selected edition after acquiring the settlement lock.
CREATE OR REPLACE FUNCTION public.flow_reading_scope(p_edition bigint,p_login bytea,p_source smallint)
RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    actor bigint;
    chapter bigint;
    book bigint;
    tier text;
    adult boolean;
    plaintext boolean;
    bodyless boolean;
    version bigint;
    readable boolean;
    entitled boolean;
    archived boolean;
BEGIN
    IF p_edition IS NULL OR p_edition<=0 OR p_login IS NULL
       OR octet_length(p_login)<>32 OR p_source IS NULL OR p_source NOT BETWEEN 0 AND 5
       THEN RETURN false; END IF;
    -- The accepted fast path retains the keyed current BASIC check.
    IF p_source=0 AND public.flow_reading_current_free(p_edition,p_login) THEN RETURN true; END IF;
    IF p_source<>5 THEN
        SELECT u.id,u.adult_enabled INTO actor,adult
        FROM public.sessions s JOIN public.users u ON u.id=s.user_id
        WHERE s.token_hash=p_login AND s.revoked_at IS NULL
          AND s.expires_at>clock_timestamp() AND u.account_state='active'
        FOR SHARE OF s,u;
        IF NOT FOUND THEN RETURN false; END IF;
    END IF;
    SELECT c.id,b.id,b.access_level,
           coalesce(octet_length(v.body_markdown)>0,false),v.body_markdown IS NULL
      INTO chapter,book,tier,plaintext,bodyless
    FROM public.chapter_versions v
    JOIN public.chapters c ON c.id=v.chapter_id
    JOIN public.books b ON b.id=c.book_id
    WHERE v.id=p_edition AND b.id=(SELECT target.book_id FROM public.chapter_versions ver
           JOIN public.chapters target ON target.id=ver.chapter_id WHERE ver.id=p_edition)
      AND NOT b.admin_hold AND NOT b.is_deleted AND NOT c.admin_hold AND NOT c.is_deleted
      AND b.visibility_status='active'
    FOR SHARE OF b,c,v;
    IF NOT FOUND OR tier NOT IN ('basic','adult','pro_adult') THEN RETURN false; END IF;
    IF p_source=5 AND tier<>'basic' THEN RETURN false; END IF;
    IF p_source<>5 AND tier<>'basic' AND NOT
       ((tier='adult' AND adult) OR (tier='pro_adult' AND EXISTS (
           SELECT 1 FROM public.user_level_grants age WHERE age.user_id=actor
             AND age.level='pro_adult' AND age.is_active FOR SHARE
       ))) THEN RETURN false; END IF;

    CASE p_source
    WHEN 0,5 THEN
        PERFORM 1 FROM public.chapters c JOIN public.books b ON b.id=c.book_id
          JOIN public.chapter_publications p ON p.chapter_id=c.id AND p.version_id=p_edition
        WHERE c.id=chapter AND b.id=book AND b.visibility='public'
          AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
          AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
          AND (c.reader_released_at IS NULL OR c.reader_released_at<=clock_timestamp())
          AND public.auth_read_free_decision(b.guest_read_mode,b.guest_open_through_chapter_no,
              b.guest_preview_percent,b.guest_policy_revision,c.chapter_no,b.access_level,
              CASE WHEN p_source=5 THEN NULL ELSE p_login END)
              IN ('full_open','full_restricted','full_authenticated')
        FOR SHARE OF p;
        IF NOT FOUND THEN RETURN false; END IF;
    WHEN 1 THEN
        PERFORM 1 FROM public.reader_saved_free_chapters pin
          JOIN public.chapters c ON c.id=pin.chapter_id
          JOIN public.books b ON b.id=c.book_id
        WHERE pin.user_id=actor AND pin.chapter_id=chapter AND pin.version_id=p_edition
          AND c.visibility='public'
          AND (c.reader_released_at IS NULL OR c.reader_released_at<=clock_timestamp())
          AND (b.visibility='public' OR b.lifecycle_status='pending_deletion'
             OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL))
        FOR SHARE OF pin;
        IF NOT FOUND THEN RETURN false; END IF;
    WHEN 2 THEN
        -- Reuse D's canonical purchase/pin/revocation policy. Never infer
        -- an owned V1 from the current publication or a Layer membership.
        PERFORM 1 FROM public.library_purchased_chapters l
          JOIN public.tor_reader_purchases p
            ON p.id=l.purchase_id AND p.user_id=l.user_id
           AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
        WHERE l.user_id=actor AND l.chapter_id=chapter AND p.version_id=p_edition
          AND public.tor_purchase_version_readable(actor,p.id,p.chapter_id,p.version_id)
        FOR SHARE OF l,p;
        IF NOT FOUND OR NOT EXISTS (
            SELECT 1 FROM public.library_purchased_chapters current_pin
            WHERE current_pin.user_id=actor AND current_pin.chapter_id=chapter
              AND public.tor_purchase_version_readable(actor,current_pin.purchase_id,chapter,p_edition)
        ) THEN RETURN false; END IF;
    WHEN 3 THEN
        -- Same D current Layer term/ordinary-deletion decision as
        -- PgLayerChapterEntitlements::resolve_entitlement. Exact edition.
        SELECT candidate.* INTO version,readable,entitled,archived FROM (
            SELECT cp.version_id,
                    ((b.visibility='public' OR b.lifecycle_status='pending_deletion' OR
                       (b.lifecycle_status='ordinary_deleted'
                        AND b.ordinary_deleted_at IS NOT NULL))
                     AND c.visibility='public'
                     AND c.access_level='paid' AND c.price_amount>0
                     AND viewer.account_state='active'
                     AND b.visibility_status='active'
                     AND COALESCE((
                         b.access_level='basic'
                         OR (b.access_level='adult' AND viewer.adult_enabled)
                         OR (b.access_level='pro_adult' AND EXISTS (
                             SELECT 1 FROM public.user_level_grants AS age_grant
                             WHERE age_grant.user_id=viewer.id
                               AND age_grant.level='pro_adult'
                               AND age_grant.is_active
                         ))
                     ), FALSE)
                     AND NOT b.admin_hold AND NOT b.is_deleted
                     AND NOT c.admin_hold AND NOT c.is_deleted
                     AND (c.reader_released_at IS NULL
                          OR c.reader_released_at<=now())) AS readable,
                    EXISTS (
                        SELECT 1 FROM public.commerce_layer_terms t
                        JOIN public.commerce_layer_versions origin
                          ON origin.id=t.access_origin_version_id
                         AND origin.layer_id=t.layer_id
                        JOIN public.commerce_layer_versions v
                          ON v.layer_id=t.layer_id
                         AND v.version_no>=origin.version_no
                         AND (t.expires_at IS NULL OR v.created_at<t.expires_at)
                        JOIN public.commerce_layer_version_books vb
                          ON vb.layer_version_id=v.id
                        WHERE t.user_id=actor AND vb.book_id=c.book_id
                          AND (b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                               OR v.created_at < COALESCE((
                                   SELECT req.requested_at
                                   FROM public.book_ordinary_deletion_requests req
                                   WHERE req.book_id=b.id
                                     AND req.request_revision=b.lifecycle_revision
                                       - CASE WHEN b.lifecycle_status='pending_deletion'
                                              THEN 0 ELSE 1 END
                               ),b.ordinary_deleted_at))
                          AND (b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                               OR (EXISTS (
                                       SELECT 1 FROM public.commerce_layer_terms legacy
                                       WHERE legacy.user_id=t.user_id
                                         AND legacy.layer_id=t.layer_id
                                         AND legacy.access_origin_version_id=t.access_origin_version_id
                                         AND legacy.purchased_at<COALESCE((
                                             SELECT req.requested_at
                                             FROM public.book_ordinary_deletion_requests req
                                             WHERE req.book_id=b.id
                                               AND req.request_revision=b.lifecycle_revision
                                       - CASE WHEN b.lifecycle_status='pending_deletion'
                                              THEN 0 ELSE 1 END
                                         ),b.ordinary_deleted_at)
                                         AND (legacy.expires_at IS NULL
                                              OR legacy.expires_at>COALESCE((
                                                  SELECT req.requested_at
                                                  FROM public.book_ordinary_deletion_requests req
                                                  WHERE req.book_id=b.id
                                                    AND req.request_revision=b.lifecycle_revision
                                       - CASE WHEN b.lifecycle_status='pending_deletion'
                                              THEN 0 ELSE 1 END
                                              ),b.ordinary_deleted_at))
                                   )))
                          AND t.started_at<=now()
                          AND (t.expires_at IS NULL OR t.expires_at>now())
                          AND NOT EXISTS (
                              SELECT 1 FROM public.commerce_layer_term_revocations r
                              WHERE r.term_id=t.id
                          )
                    ) AS entitled,
                    (b.lifecycle_status IN ('pending_deletion','ordinary_deleted')) AS archived
             FROM public.chapters c
             JOIN public.books b ON b.id=c.book_id
             JOIN public.users AS viewer ON viewer.id=actor
             LEFT JOIN public.chapter_publications cp ON cp.chapter_id=c.id
             WHERE c.id=chapter
        ) candidate;
        IF NOT FOUND OR version IS DISTINCT FROM p_edition OR readable IS NOT TRUE
           OR entitled IS NOT TRUE THEN RETURN false; END IF;
    WHEN 4 THEN
        -- Same D historical FREE Layer snapshot and live-term predicate.
        SELECT snapshot.version_id INTO version
             FROM public.book_layer_free_archive_versions snapshot
             JOIN public.chapters c ON c.id=snapshot.chapter_id
               AND c.book_id=snapshot.book_id
             JOIN public.chapter_versions frozen ON frozen.id=snapshot.version_id
               AND frozen.chapter_id=c.id
             JOIN public.books b ON b.id=c.book_id
             JOIN public.book_ordinary_deletion_requests req
               ON req.book_id=b.id AND req.request_revision=snapshot.request_revision
             JOIN public.users viewer ON viewer.id=actor AND viewer.account_state='active'
             WHERE c.id=chapter AND c.access_level='free' AND c.price_amount=0
               AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
               AND (
                 (b.lifecycle_status='pending_deletion'
                  AND b.lifecycle_revision=req.request_revision)
                 OR
                 (b.lifecycle_status='ordinary_deleted'
                  AND b.ordinary_deleted_at IS NOT NULL
                  AND b.lifecycle_revision=req.request_revision+1)
               )
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (
                    b.access_level='basic'
                    OR (b.access_level='adult' AND viewer.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM public.user_level_grants age
                        WHERE age.user_id=viewer.id AND age.level='pro_adult'
                          AND age.is_active
                    ))
               )
               AND EXISTS (
                    SELECT 1 FROM public.commerce_layer_terms t
                    JOIN public.commerce_layer_versions origin
                      ON origin.id=t.access_origin_version_id
                     AND origin.layer_id=t.layer_id
                    JOIN public.commerce_layer_versions v ON v.layer_id=t.layer_id
                     AND v.version_no>=origin.version_no
                     AND (t.expires_at IS NULL OR v.created_at<t.expires_at)
                    JOIN public.commerce_layer_version_books vb
                      ON vb.layer_version_id=v.id AND vb.book_id=b.id
                    WHERE t.user_id=viewer.id
                      AND v.created_at<req.requested_at
                      AND t.started_at<=now()
                      AND (t.expires_at IS NULL OR t.expires_at>now())
                      AND NOT EXISTS (
                          SELECT 1 FROM public.commerce_layer_term_revocations r
                          WHERE r.term_id=t.id
                      )
                      AND EXISTS (
                          SELECT 1 FROM public.commerce_layer_terms legacy
                          WHERE legacy.user_id=t.user_id
                            AND legacy.layer_id=t.layer_id
                            AND legacy.access_origin_version_id=t.access_origin_version_id
                            AND legacy.purchased_at<req.requested_at
                            AND (legacy.expires_at IS NULL
                                 OR legacy.expires_at>req.requested_at)
                      )
               )
             ORDER BY snapshot.request_revision DESC LIMIT 1;
        IF NOT FOUND OR version IS DISTINCT FROM p_edition THEN RETURN false; END IF;
    ELSE RETURN false;
    END CASE;

    -- The delivery path checked bytes, digest and source before signing.
    -- Here the exact immutable edition must still have a valid representation.
    IF plaintext THEN RETURN p_source IN (0,1,5); END IF;
    IF NOT bodyless THEN RETURN false; END IF;
    PERFORM 1 FROM public.chapter_versions v
      JOIN public.storage_objects o ON o.id=v.storage_object_id
        AND o.plaintext_sha256=v.content_sha256
      JOIN public.chapter_encrypted_release_events r
        ON r.chapter_id=v.chapter_id AND r.version_id=v.id AND r.storage_object_id=o.id
      JOIN public.chapter_reader_manifests m
        ON m.chapter_id=v.chapter_id AND m.version_id=v.id
        AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
    WHERE v.id=p_edition AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
      AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
      AND NOT EXISTS (SELECT 1 FROM public.free_chapter_storage_objects f
                       WHERE f.chapter_id=v.chapter_id AND f.version_id=v.id)
      AND NOT EXISTS (SELECT 1 FROM public.free_edition_active_storage a
                       WHERE a.chapter_id=v.chapter_id AND a.version_id=v.id)
    FOR SHARE OF o,r,m;
    IF FOUND THEN RETURN true; END IF;
    IF p_source IN (2,3) THEN RETURN false; END IF;
    -- Retained legacy SINGLE or exact active PACK metadata. No fallback
    -- from an encrypted identity or staged object to a legacy identity.
    RETURN EXISTS (
        SELECT 1 FROM public.chapter_versions v
        LEFT JOIN public.free_edition_active_storage a ON a.chapter_id=v.chapter_id AND a.version_id=v.id
        LEFT JOIN public.free_edition_storage_generations g ON g.chapter_id=a.chapter_id
           AND g.version_id=a.version_id AND g.generation=a.generation
        WHERE v.id=p_edition AND v.storage_object_id IS NULL
          AND ((g.placement_kind='pack' AND g.content_sha256=v.content_sha256
                  AND EXISTS (SELECT 1 FROM public.free_storage_packs pack WHERE pack.id=g.pack_id))
               OR EXISTS (
                  SELECT 1 FROM public.free_chapter_storage_objects f
                  JOIN public.d001_free_single_admission_gates gate
                    ON gate.chapter_id=f.chapter_id AND gate.version_id=f.version_id AND gate.sealed_at IS NULL
                  WHERE f.chapter_id=v.chapter_id AND f.version_id=v.id AND f.sha256=v.content_sha256
                    AND (a.generation IS NULL OR (g.placement_kind='single'
                       AND g.content_sha256=f.sha256 AND g.size_bytes=f.size_bytes))
               ))
    );
END $$;
