-- Synthetic skew, never an export of readers or a production taxonomy.
DO $$
BEGIN
 IF current_database()<>'tor_ci' OR current_user<>'tor_app'
    OR EXISTS (SELECT 1 FROM books) THEN
   RAISE EXCEPTION 'expected empty isolated app database';
 END IF;
END $$;
-- Bound transition tables, trigger queues and statement memory on the runner.
SELECT format($seed$
  INSERT INTO books(id,source_identity,target_language,title,visibility,access_level,genres,tags,fandoms)
  SELECT n,'ci:unified:'||n,'ru','Home '||n,
         CASE WHEN n%%97=0 THEN 'draft' ELSE 'public' END,
         CASE n%%20 WHEN 0 THEN 'pro_adult' WHEN 1 THEN 'adult' ELSE 'basic' END,
         ARRAY['g'||(n%%101)],
         ARRAY['t'||(n%%10007),'b'||(n%%73)] ||
           CASE WHEN n%%5<3 THEN ARRAY['common'] ELSE '{}'::text[] END,
         CASE WHEN n%%3=0 THEN ARRAY['f'||(n%%4001)] ELSE '{}'::text[] END
    FROM generate_series(%s,%s) n
$seed$,lo,lo+9999)
FROM generate_series(1,1000000,10000) lo
\gexec

INSERT INTO users(email_normalized,display_name,password_hash)
SELECT 'unified'||n||'@example.invalid','Unified '||n,'$argon2id$fixture'
FROM generate_series(0,129) n;
-- Deterministic disposable CI sessions only.
INSERT INTO sessions(token_hash,user_id,expires_at)
SELECT sha256(convert_to(lpad(n::text,43,'0'),'UTF8')),u.id,now()+interval '2 hours'
FROM generate_series(0,129) n JOIN users u ON u.email_normalized='unified'||n||'@example.invalid';
INSERT INTO rec_preference_accounts(user_id)
SELECT id FROM users WHERE email_normalized LIKE 'unified%@example.invalid';
INSERT INTO rec_topic_preferences(user_id,revision,preferred_genres,preferred_tags,preferred_fandoms)
SELECT u.id,1,ARRAY['g'||(n%101)],ARRAY['common','t'||n],ARRAY['f'||n]
FROM generate_series(1,128) n JOIN users u ON u.email_normalized='unified'||n||'@example.invalid';

-- Probe-only reader: the HTTP driver still rotates through users 1..128.
-- Exercise non-empty genre/tag/fandom exclusions (books 2, 3 and 6).
INSERT INTO rec_topic_preferences(user_id,revision,excluded_genres,excluded_tags,excluded_fandoms)
SELECT id,1,ARRAY['g2'],ARRAY['t3'],ARRAY['f6']
FROM users WHERE email_normalized='unified129@example.invalid';

INSERT INTO account_roles(user_id,role)
SELECT id,'administrator' FROM users WHERE email_normalized='unified0@example.invalid';
BEGIN;
SELECT set_config('tor.editorial_session',encode(sha256(convert_to(repeat('0',43),'UTF8')),'hex'),true) IS NOT NULL;
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by,updated_at,daily_view_target)
SELECT n,'home_promo_strip','active',now()-interval '3 days',now()+interval '1 day',(n%100)::smallint,
       1,u.id,now()-interval '3 days',500
FROM generate_series(1,500) n CROSS JOIN users u
WHERE u.email_normalized='unified0@example.invalid' AND n%97<>0 AND n%20>1;
COMMIT;
SELECT count(*) AS books, count(*) FILTER(WHERE tags @> ARRAY['common']) AS broad FROM books;
