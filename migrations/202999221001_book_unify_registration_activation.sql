-- BOOK-UNIFY / S019–S022: approval, not a second owner action, opens a book.
-- Only verified initial approvals; no invented approvals for legacy drafts.
-- Preserve holds, hidden/blocked state, pending deletion and purchased editions.
-- Distinguish an ordinary pre-approval S3 save from the shared delayed queue.
ALTER TABLE chapters ADD COLUMN author_registration_release_pending boolean NOT NULL DEFAULT false;

CREATE FUNCTION book_unify_open_approved_registration()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Never override an explicit public -> draft transition, including when
    -- an administrator clears a hold in the same statement. Re-saving an
    -- unchanged active status is not a new approval either.
    IF OLD.visibility='draft' AND NEW.visibility='draft'
       AND NEW.registration_approval_decision_id IS NOT NULL
       AND (OLD.registration_approval_decision_id IS DISTINCT FROM NEW.registration_approval_decision_id
            OR OLD.visibility_status IS DISTINCT FROM NEW.visibility_status
            OR OLD.admin_hold
            OR OLD.lifecycle_status IN ('pending_deletion','ordinary_deleted'))
       AND NEW.visibility_status='active'
       AND NOT NEW.admin_hold AND NOT NEW.is_deleted
       AND NEW.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted') THEN
        NEW.visibility := 'public';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER book_unify_open_approved_registration
    BEFORE UPDATE OF visibility_status,registration_approval_decision_id,admin_hold,lifecycle_status
    ON books FOR EACH ROW EXECUTE FUNCTION book_unify_open_approved_registration();

-- Match the existing B first-release outbox contract. The Book row lock
-- serializes review with chapter finalization. Only current, already
-- materialized ordinary editions are candidates; queued drafts stay queued.
CREATE FUNCTION book_unify_first_releases_on_activation()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    ready RECORD;
BEGIN
    IF NEW.visibility='public' AND NEW.visibility_status='active'
       AND NEW.registration_approval_decision_id IS NOT NULL
       AND NEW.owner_user_id IS NOT NULL
       AND NOT NEW.admin_hold AND NOT NEW.is_deleted
       AND NEW.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
       AND (OLD.visibility<>'public' OR OLD.visibility_status<>'active'
            OR OLD.admin_hold
            OR OLD.lifecycle_status IN ('pending_deletion','ordinary_deleted')) THEN
        -- A prepared ordinary paid V1 has no reader pointer before approval.
        -- Require its exact attached, verified bodyless edition and manifest.
        FOR ready IN
            SELECT c.id AS chapter_id,v.id AS version_id,o.id AS object_id
            FROM chapters c
            JOIN chapter_versions v ON v.chapter_id=c.id AND v.version_no=c.edit_revision
            JOIN storage_objects o ON o.id=v.storage_object_id
            JOIN chapter_reader_manifests m ON m.chapter_id=c.id AND m.version_id=v.id
                AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
            WHERE c.book_id=NEW.id AND c.author_registration_release_pending
              AND c.visibility='draft' AND c.access_level='paid' AND c.price_amount>0
              AND c.edit_revision=1 AND v.body_markdown IS NULL
              AND NOT c.admin_hold AND NOT c.is_deleted
              AND c.author_draft_archived_at IS NULL AND NOT c.author_republication_pending
              AND c.author_delayed_gap_slots=0
              AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
              AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
              AND o.verified_at IS NOT NULL AND o.plaintext_sha256=v.content_sha256
              AND NOT EXISTS (SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM chapter_first_release_events f WHERE f.chapter_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM chapter_encrypted_release_events e WHERE e.chapter_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                              WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
            ORDER BY c.id FOR UPDATE OF c,v,o
        LOOP
            INSERT INTO chapter_publications(chapter_id,version_id)
                VALUES(ready.chapter_id,ready.version_id);
            UPDATE chapters SET visibility='public',author_registration_release_pending=false
                WHERE id=ready.chapter_id;
            INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id)
                VALUES(ready.chapter_id,ready.version_id,NEW.owner_user_id);
            INSERT INTO chapter_encrypted_release_events(chapter_id,version_id,storage_object_id)
                VALUES(ready.chapter_id,ready.version_id,ready.object_id);
            INSERT INTO outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,
                                      dedupe_key,payload,required_consumers)
            VALUES('ChapterPublished',1,'chapter',ready.chapter_id,
                   'chapter-published:' || ready.chapter_id::text || ':' || ready.version_id::text,
                   jsonb_build_object('chapter_id',ready.chapter_id,'book_id',NEW.id,
                       'version_id',ready.version_id,'published_at',clock_timestamp(),'first_release',true),
                   ARRAY['chapter_release_fanout_v1']::text[])
            ON CONFLICT(dedupe_key) DO NOTHING;
        END LOOP;

        WITH first_releases AS (
            INSERT INTO chapter_first_release_events
                (chapter_id,version_id,creator_user_id)
            SELECT c.id,p.version_id,NEW.owner_user_id
            FROM chapters c
            JOIN chapter_publications p ON p.chapter_id=c.id
            WHERE c.book_id=NEW.id AND c.visibility='public'
              AND c.access_level='free' AND c.price_amount=0
              AND NOT c.admin_hold AND NOT c.is_deleted
              AND c.author_draft_archived_at IS NULL
              AND NOT c.author_republication_pending
              AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
            ON CONFLICT(chapter_id) DO NOTHING
            RETURNING chapter_id,version_id
        )
        INSERT INTO outbox_events
            (event_type,schema_version,aggregate_kind,aggregate_id,
             dedupe_key,payload,required_consumers)
        SELECT 'ChapterPublished',1,'chapter',r.chapter_id,
               'chapter-published:' || r.chapter_id::text || ':' || r.version_id::text,
               jsonb_build_object('chapter_id',r.chapter_id,'book_id',NEW.id,
                   'version_id',r.version_id,'published_at',clock_timestamp(),'first_release',true),
               ARRAY['chapter_release_fanout_v1']::text[]
        FROM first_releases r
        WHERE true
        ON CONFLICT(dedupe_key) DO NOTHING;
        -- Existing guest-prefix reconciliation sweeps live publications,
        -- including editions opened by this transition. No public object copy.
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER book_unify_first_releases_on_activation
    AFTER UPDATE OF visibility,visibility_status,registration_approval_decision_id,admin_hold,lifecycle_status
    ON books FOR EACH ROW EXECUTE FUNCTION book_unify_first_releases_on_activation();

UPDATE books SET visibility='public'
WHERE registration_approval_decision_id IS NOT NULL
  AND visibility='draft' AND visibility_status='active'
  AND NOT admin_hold AND NOT is_deleted
  AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted');
