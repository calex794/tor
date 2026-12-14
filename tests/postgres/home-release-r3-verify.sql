-- Verify the additive migration and transactional projection on installed data.
DO $r3_check$
DECLARE
    cid bigint;
    vid bigint;
    uid bigint;
    bid bigint;
BEGIN
    IF current_database() <> 'tor_migrations_upgrade' THEN
        RAISE EXCEPTION 'wrong R3 upgrade database';
    END IF;
    IF EXISTS (
        (SELECT chapter_id,book_id,released_at FROM r3_upgrade_expected
         EXCEPT SELECT chapter_id,book_id,released_at FROM home_release_facts)
        UNION ALL
        (SELECT chapter_id,book_id,released_at FROM home_release_facts
         EXCEPT SELECT chapter_id,book_id,released_at FROM r3_upgrade_expected)
    ) THEN
        RAISE EXCEPTION 'R3 installed backfill differs from pre-migration snapshot';
    END IF;
    IF (SELECT count(*) FROM home_release_facts f JOIN books b ON b.id=f.book_id
        WHERE b.source_identity LIKE 'ci:r3-upgrade:%')<>4 THEN
        RAISE EXCEPTION 'historical R3 facts lost or invented';
    END IF;

    SELECT c.id,p.version_id,b.owner_user_id,b.id INTO STRICT cid,vid,uid,bid
    FROM books b JOIN chapters c ON c.book_id=b.id
    JOIN chapter_publications p ON p.chapter_id=c.id
    WHERE b.source_identity='ci:r3-upgrade:1' AND c.chapter_no=3;

    IF EXISTS(SELECT 1 FROM home_release_facts WHERE chapter_id=cid) THEN
        RAISE EXCEPTION 'publication pointer without first release was projected';
    END IF;
    BEGIN
        INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id)
        VALUES(cid,vid,uid);
        IF NOT EXISTS (
            SELECT 1 FROM home_release_facts f
            JOIN chapter_first_release_events e USING(chapter_id)
            WHERE f.chapter_id=cid AND f.book_id=bid AND f.released_at=e.created_at
        ) THEN
            RAISE EXCEPTION 'projection missing inside release transaction';
        END IF;
        RAISE EXCEPTION 'intentional R3 rollback' USING ERRCODE='PZ001';
    EXCEPTION WHEN SQLSTATE 'PZ001' THEN
        NULL;
    END;
    IF EXISTS(SELECT 1 FROM chapter_first_release_events WHERE chapter_id=cid)
       OR EXISTS(SELECT 1 FROM home_release_facts WHERE chapter_id=cid) THEN
        RAISE EXCEPTION 'rolled-back first release or projection remained';
    END IF;

    -- Test the same insert again and commit through the outer statement.
    INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id)
    VALUES(cid,vid,uid);
END
$r3_check$;

-- Independent statement observes the committed event and projection together.
DO $r3_commit_check$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM books b JOIN chapters c ON c.book_id=b.id
        JOIN chapter_first_release_events e ON e.chapter_id=c.id
        JOIN home_release_facts f ON f.chapter_id=c.id
        WHERE b.source_identity='ci:r3-upgrade:1' AND c.chapter_no=3
          AND f.book_id=b.id AND f.released_at=e.created_at
    ) OR EXISTS (
        (SELECT e.chapter_id,c.book_id,e.created_at
         FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
         EXCEPT SELECT chapter_id,book_id,released_at FROM home_release_facts)
        UNION ALL
        (SELECT chapter_id,book_id,released_at FROM home_release_facts
         EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
         FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id)
    ) THEN
        RAISE EXCEPTION 'R3 commit or source-projection parity failed';
    END IF;
END
$r3_commit_check$;
DROP TABLE r3_upgrade_expected;
\echo HOME_RELEASE_R3_UPGRADE_ROLLBACK_PASS
