-- Evidence-only projection of labels, NOT a new installed migration.
DO $guard$
BEGIN
 IF current_database()<>'tor_ci' OR current_user<>'tor_migrator' THEN
   RAISE EXCEPTION 'wrong topic projection database or role';
 END IF;
END
$guard$;
CREATE TABLE public.diag_home_topic_postings (
 kind smallint NOT NULL CHECK(kind BETWEEN 0 AND 2),
 term text NOT NULL,
 book_id bigint NOT NULL,
 PRIMARY KEY(kind,term,book_id)
);
INSERT INTO public.diag_home_topic_postings(kind,term,book_id)
SELECT DISTINCT t.kind,t.term,b.id
FROM books b
CROSS JOIN LATERAL (
 SELECT 0::smallint AS kind,unnest(b.genres) AS term
 UNION ALL SELECT 1::smallint,unnest(b.tags)
 UNION ALL SELECT 2::smallint,unnest(b.fandoms)
) t WHERE t.term IS NOT NULL AND t.term<>'';
REVOKE ALL ON public.diag_home_topic_postings FROM PUBLIC,tor_app;
GRANT SELECT ON public.diag_home_topic_postings TO tor_app;
ANALYZE public.diag_home_topic_postings;
SELECT 'HOME_TOPIC_PROJECTION',count(*),
 pg_relation_size('public.diag_home_topic_postings'),
 pg_indexes_size('public.diag_home_topic_postings'),
 pg_total_relation_size('public.diag_home_topic_postings')
FROM public.diag_home_topic_postings;
