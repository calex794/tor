-- Installed, nonempty upgrade fixture. Never use outside the migration CI DB.
DO $r3_seed$
DECLARE
    owner_id bigint;
    bid bigint;
    cid bigint;
    vid bigint;
    b integer;
    n integer;
BEGIN
    IF current_database() <> 'tor_migrations_upgrade' THEN
        RAISE EXCEPTION 'wrong R3 upgrade database';
    END IF;
    IF to_regclass('public.home_release_facts') IS NOT NULL THEN
        RAISE EXCEPTION 'R3 seed must run before migration';
    END IF;

    INSERT INTO users(email_normalized,display_name,password_hash)
    VALUES('r3-upgrade@example.invalid','R3 upgrade owner','$argon2id$ci-only')
    RETURNING id INTO owner_id;
    FOR b IN 1..2 LOOP
        INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
        VALUES('ci:r3-upgrade:' || b,'ru','R3 retained ' || b,'public','basic',owner_id)
        RETURNING id INTO bid;
        FOR n IN 1..3 LOOP
            INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
            VALUES(bid,n,'R3 retained chapter','public','free',0)
            RETURNING id INTO cid;
            INSERT INTO chapter_versions(chapter_id,version_no,body_markdown,content_sha256)
            VALUES(cid,1,'R3 retained body ' || n,
                   sha256(convert_to('R3 retained body ' || n,'UTF8')))
            RETURNING id INTO vid;
            INSERT INTO chapter_publications(chapter_id,version_id)
            VALUES(cid,vid);
            IF n<=2 THEN
                -- Four historical first-release facts. Same timestamp in
                -- both books exercises the descending book ID tie-break.
                INSERT INTO chapter_first_release_events
                    (chapter_id,version_id,creator_user_id,created_at)
                VALUES(cid,vid,owner_id,'2025-01-01 00:00:00+00'::timestamptz
                       + n*interval '1 minute');
            END IF;
        END LOOP;
        IF b=2 THEN
            UPDATE books SET admin_hold=true WHERE id=bid;
        END IF;
    END LOOP;
END
$r3_seed$;

-- This snapshot covers every preexisting canonical fact, including held
-- books; authority is not part of this metadata projection.
CREATE TABLE public.r3_upgrade_expected AS
SELECT e.chapter_id,c.book_id,e.created_at AS released_at
FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id;

DO $r3_seed_check$
BEGIN
    IF (SELECT count(*) FROM r3_upgrade_expected f JOIN books b ON b.id=f.book_id
        WHERE b.source_identity LIKE 'ci:r3-upgrade:%')<>4 THEN
        RAISE EXCEPTION 'missing four historical R3 fixture facts';
    END IF;
END
$r3_seed_check$;
