\set ON_ERROR_STOP on
-- Run only against an empty, disposable tor_ci fixture on a loopback PostgreSQL.
-- Usage: psql ... -v catalog_size=100000 -f seed_scale_catalog.sql
BEGIN;
DO $$
BEGIN
  IF current_database() <> 'tor_ci'
    OR current_user <> 'tor_app'
    OR current_setting('tor.flow_scale_ci', true) IS DISTINCT FROM 'disposable'
    OR EXISTS (SELECT 1 FROM public.books LIMIT 1)
  THEN RAISE EXCEPTION 'SCALE requires the fresh marked tor_ci application database'; END IF;
END $$;
SELECT set_config('tor.flow_scale_fixture_size', :'catalog_size', true);
DO $fixture_size$
BEGIN
  IF current_setting('tor.flow_scale_fixture_size')::integer NOT IN (100000,1000000)
  THEN RAISE EXCEPTION 'unsupported fixture size'; END IF;
END $fixture_size$;

-- Match the existing PERF-252 read URLs, with source identity unique to SCALE.
INSERT INTO public.books (id,source_identity,target_language,title,visibility,genres,tags,fandoms,access_level)
SELECT n, 'ci:flow-scale:book:'||n, 'ru', 'Load FLOW book '||n, 'public',
       CASE WHEN n % 10 = 0 THEN ARRAY['fantasy'] ELSE ARRAY[]::text[] END,
       CASE WHEN n % 10 = 0 THEN ARRAY['fiction'] ELSE ARRAY[]::text[] END,
       CASE WHEN n % 20 = 0 THEN ARRAY['world'] ELSE ARRAY[]::text[] END,
       'basic'
FROM generate_series(1,current_setting('tor.flow_scale_fixture_size')::integer) AS n;

-- 100 released free chapters; preserve explicit PERF-252 progress fixture IDs.
INSERT INTO public.chapters (id,book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT CASE WHEN n=2 THEN 401 ELSE 100+n END, 1, n, 'FLOW scale chapter '||n, 'public','free',0
FROM generate_series(1,100) AS n;
INSERT INTO public.chapter_versions (id,chapter_id,version_no,body_markdown)
SELECT CASE WHEN n=2 THEN 501 ELSE 200+n END,
       CASE WHEN n=2 THEN 401 ELSE 100+n END,1, repeat('FLOW test paragraph. ',300)
FROM generate_series(1,100) AS n;
INSERT INTO public.chapter_publications (chapter_id,version_id)
SELECT CASE WHEN n=2 THEN 401 ELSE 100+n END,
       CASE WHEN n=2 THEN 501 ELSE 200+n END
FROM generate_series(1,100) AS n;
DO $$
BEGIN
  IF (SELECT count(*) FROM public.books) <> current_setting('tor.flow_scale_fixture_size')::integer
  OR (SELECT count(*) FROM public.chapter_publications) <> 100
  THEN RAISE EXCEPTION 'SCALE seeding did not publish the exact catalogue'; END IF;
END $$;
COMMIT;
