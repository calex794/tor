-- Isolated clone of the installed pre-R3 schema. No production data.
DO $guard$
BEGIN
    IF current_database() <> 'tor_migrations_r3_cost'
       OR current_user <> 'postgres'
       OR to_regclass('public.home_release_facts') IS NOT NULL
       OR NOT EXISTS(SELECT 1 FROM users WHERE email_normalized='r3-upgrade@example.invalid')
    THEN
        RAISE EXCEPTION 'wrong R3 cost fixture';
    END IF;
END
$guard$;

INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
SELECT 'ci:r3-cost:'||g,'ru','R3 cost book '||g,'public','basic',u.id
FROM generate_series(1,61) g
CROSS JOIN users u WHERE u.email_normalized='r3-upgrade@example.invalid';

CREATE TABLE r3_cost_books AS
SELECT id AS book_id, split_part(source_identity,':',3)::integer AS cohort
FROM books WHERE source_identity LIKE 'ci:r3-cost:%';
ALTER TABLE r3_cost_books ADD PRIMARY KEY(book_id);

-- 30k recent held facts, 30 older visible facts and 1k unpublished-event
-- pointers for repeating the same insertion batch on either schema.
INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT b.book_id,n,'R3 cost chapter','public','free',0
FROM r3_cost_books b
CROSS JOIN LATERAL generate_series(1,CASE WHEN b.cohort BETWEEN 31 AND 60 THEN 1 ELSE 1000 END) n;

INSERT INTO chapter_versions(chapter_id,version_no,body_markdown,content_sha256)
SELECT c.id,1,'R3 cost body',sha256(convert_to('R3 cost body','UTF8'))
FROM chapters c JOIN r3_cost_books b ON b.book_id=c.book_id;

INSERT INTO chapter_publications(chapter_id,version_id)
SELECT c.id,v.id FROM chapters c JOIN r3_cost_books b ON b.book_id=c.book_id
JOIN chapter_versions v ON v.chapter_id=c.id AND v.version_no=1;

INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id,created_at)
SELECT c.id,p.version_id,b.owner_user_id,
       CASE WHEN cohort<=30 THEN now()-c.chapter_no*interval '1 microsecond'
            ELSE TIMESTAMPTZ '2025-01-01 00:00:00+00'+cohort*interval '1 minute' END
FROM chapters c JOIN r3_cost_books f ON f.book_id=c.book_id
JOIN books b ON b.id=c.book_id JOIN chapter_publications p ON p.chapter_id=c.id
WHERE cohort<=60;

UPDATE books SET admin_hold=true
WHERE id IN (SELECT book_id FROM r3_cost_books WHERE cohort<=30);

DO $check$
BEGIN
    IF (SELECT count(*) FROM r3_cost_books)<>61
       OR (SELECT count(*) FROM chapters c JOIN r3_cost_books b ON b.book_id=c.book_id)<>31030
       OR (SELECT count(*) FROM chapter_first_release_events e JOIN chapters c ON c.id=e.chapter_id
           JOIN r3_cost_books b ON b.book_id=c.book_id)<>30030
    THEN RAISE EXCEPTION 'incomplete R3 cost seed'; END IF;
END
$check$;
ANALYZE;
