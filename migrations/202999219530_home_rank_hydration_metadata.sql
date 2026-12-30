-- Append metadata already read by HOME from books, preserving the existing
-- canonical recommendation eligibility view, grants, and security barrier.
-- Refuse migration if this installation's canonical gate has diverged.
CREATE TEMP VIEW home_rank_original_gate_check AS
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,
       b.created_at,b.access_level
FROM public.books AS b
LEFT JOIN public.book_recommendation_audiences AS a ON a.book_id=b.id
WHERE b.visibility='public' AND b.visibility_status='active'
  AND b.lifecycle_status<>'pending_deletion'
  AND NOT b.admin_hold AND NOT b.is_deleted
  AND (
      (b.access_level='basic' AND COALESCE(a.audience,'general')='general')
      OR (b.access_level IN ('adult','pro_adult')
          AND COALESCE(a.audience,'general') IN ('general','adult'))
  );

DO $home$
BEGIN
    IF pg_get_viewdef('public.rec_materializable_books'::regclass, false)
        IS DISTINCT FROM pg_get_viewdef('pg_temp.home_rank_original_gate_check'::regclass, false)
    OR NOT EXISTS (
        SELECT 1 FROM pg_class WHERE oid='public.rec_materializable_books'::regclass
          AND 'security_barrier=true'=ANY(reloptions)
    ) THEN
        RAISE EXCEPTION 'HOME rank metadata migration requires the canonical S020 gate';
    END IF;
END
$home$;

DROP VIEW pg_temp.home_rank_original_gate_check;

CREATE OR REPLACE VIEW public.rec_materializable_books WITH (security_barrier=true) AS
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,
       b.created_at,b.access_level,b.owner_user_id,b.fandoms
FROM public.books AS b
LEFT JOIN public.book_recommendation_audiences AS a ON a.book_id=b.id
WHERE b.visibility='public' AND b.visibility_status='active'
  AND b.lifecycle_status<>'pending_deletion'
  AND NOT b.admin_hold AND NOT b.is_deleted
  AND (
      (b.access_level='basic' AND COALESCE(a.audience,'general')='general')
      OR (b.access_level IN ('adult','pro_adult')
          AND COALESCE(a.audience,'general') IN ('general','adult'))
  );
