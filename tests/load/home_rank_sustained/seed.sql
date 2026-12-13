-- Only called by guarded home_mixed_ci.sh against disposable tor_ci.
-- Keep the existing 100k load fixture. All session material is synthetic.
BEGIN;
DO $$
BEGIN
    IF current_database() <> 'tor_ci' OR current_user <> 'tor_app' THEN
        RAISE EXCEPTION 'wrong disposable database or role';
    END IF;
    IF (SELECT count(*) FROM rec_materializable_books
        WHERE id BETWEEN 4001 AND 7000 AND access_level='basic') <> 3000 THEN
        RAISE EXCEPTION 'missing 3000 basic visible candidate books';
    END IF;
    IF EXISTS (SELECT 1 FROM editorial_campaigns
               WHERE slot='home_promo_strip' AND status='active'
                 AND starts_at<=now() AND ends_at>now()) THEN
        RAISE EXCEPTION 'unexpected existing live home campaigns';
    END IF;
END $$;

INSERT INTO users(email_normalized,display_name,password_hash)
VALUES ('home-load-admin@example.invalid','Home load admin','$argon2id$fixture');
INSERT INTO sessions(token_hash,user_id,expires_at)
SELECT decode(repeat('a7',32),'hex'),id,now()+interval '1 day'
FROM users WHERE email_normalized='home-load-admin@example.invalid';
INSERT INTO account_roles(user_id,role)
SELECT id,'administrator' FROM users
WHERE email_normalized='home-load-admin@example.invalid';

INSERT INTO users(email_normalized,display_name,password_hash)
SELECT 'home-load-reader-'||g||'@example.invalid','Home load reader '||g,'$argon2id$fixture'
FROM generate_series(1,500) g;
INSERT INTO sessions(token_hash,user_id,expires_at)
SELECT sha256(convert_to(lpad(g::text,43,'0'),'UTF8')),u.id,now()+interval '1 day'
FROM generate_series(1,500) g
JOIN users u ON u.email_normalized='home-load-reader-'||g||'@example.invalid';
INSERT INTO rec_preference_accounts(user_id)
SELECT id FROM users WHERE email_normalized LIKE 'home-load-reader-%@example.invalid'
ON CONFLICT DO NOTHING;
-- Every member hides one eligible editorial book, different across the cohort.
INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
SELECT u.id,4051+((g-1)%40),true,1,now()+interval '1 day'
FROM generate_series(1,500) g
JOIN users u ON u.email_normalized='home-load-reader-'||g||'@example.invalid';

SELECT set_config('tor.editorial_session',repeat('a7',32),true) IS NOT NULL;
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT 4001+((g-1)%3000),'home_promo_strip','active',now()-interval '1 hour',
       now()+interval '1 day',
       CASE WHEN g<=40 THEN 100 WHEN g<=3000 THEN 50 ELSE 10 END,2,u.id
FROM generate_series(1,10000) g
CROSS JOIN users u WHERE u.email_normalized='home-load-admin@example.invalid';
-- Independent organic Hide and permanently held books across both pools.
INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
SELECT u.id,99961+((g-1)%40),true,1,now()+interval '1 day'
FROM generate_series(1,500) g
JOIN users u ON u.email_normalized='home-load-reader-'||g||'@example.invalid';
UPDATE books SET admin_hold=true WHERE id BETWEEN 4001 AND 4020
    OR id BETWEEN 99901 AND 99920;

-- A real historical workload for the release shelf. These are synthetic
-- canonical first-release facts, not a proof of the author command path.
INSERT INTO chapters(id,book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT 10000000+g,10000+g,10001,'Mixed load chapter','public','free',0
FROM generate_series(1,30000) g;
INSERT INTO chapter_versions(id,chapter_id,version_no,body_markdown)
SELECT 20000000+g,10000000+g,1,'Isolated first release'
FROM generate_series(1,30000) g;
INSERT INTO chapter_publications(chapter_id,version_id)
SELECT 10000000+g,20000000+g FROM generate_series(1,30000) g;
INSERT INTO chapter_first_release_events(chapter_id,version_id,creator_user_id,created_at)
SELECT 10000000+g,20000000+g,u.id,
       now()-interval '2 days'+((g-1)/10)*interval '1 second'
FROM generate_series(1,30000) g CROSS JOIN users u
WHERE u.email_normalized='home-load-admin@example.invalid';

-- Check the exact seeded rows before committing, and retain every count
-- including the earlier purchase/reader smoke's additional legitimate IDs.
DO $$
DECLARE
    catalogue bigint;
    held bigint;
    campaigns bigint;
    campaign_books bigint;
    readers bigint;
    preferences bigint;
    releases bigint;
    visible_basic bigint;
    outside_dense bigint;
BEGIN
    SELECT count(*) INTO catalogue FROM books
    WHERE id BETWEEN 1 AND 100000 AND source_identity='ci:load:book:'||id;
    SELECT count(*) INTO held FROM books
    WHERE admin_hold AND (id BETWEEN 4001 AND 4020 OR id BETWEEN 99901 AND 99920);
    SELECT count(*),count(DISTINCT book_id) INTO campaigns,campaign_books
    FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active'
      AND starts_at<=now() AND ends_at>now();
    SELECT count(*) INTO readers FROM users
    WHERE email_normalized LIKE 'home-load-reader-%@example.invalid';
    SELECT count(*) INTO preferences FROM rec_book_preferences p JOIN users u ON u.id=p.user_id
    WHERE u.email_normalized LIKE 'home-load-reader-%@example.invalid'
      AND p.hidden AND p.expires_at>now();
    SELECT count(*) INTO releases FROM chapter_first_release_events
    WHERE chapter_id BETWEEN 10000001 AND 10030000;
    SELECT count(*),count(*) FILTER(WHERE id NOT BETWEEN 1 AND 100000)
    INTO visible_basic,outside_dense FROM rec_materializable_books WHERE access_level='basic';
    RAISE NOTICE 'HOME_MIXED_FIXTURE catalogue=% held=% campaigns=% campaign_books=% readers=% preferences=% releases=% eligible_basic=% outside_dense=%',
        catalogue,held,campaigns,campaign_books,readers,preferences,releases,visible_basic,outside_dense;
    IF catalogue<>100000 OR held<>40 OR campaigns<>10000 OR campaign_books<>3000
       OR readers<>500 OR preferences<>1000 OR releases<>30000
       OR visible_basic<99000 OR visible_basic>101000
       OR EXISTS(SELECT 1 FROM rec_materializable_books WHERE access_level='basic' AND id<=0) THEN
        RAISE EXCEPTION 'home fixture counts mismatch';
    END IF;
END $$;
COMMIT;
