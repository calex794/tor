-- SEO-TAXONOMY-02: preserve the installed FLOW-07 table and its constraints.
-- No rewrite of the retained historical page snapshots. New topic rows share
-- the same source/day lifecycle, transaction, retention and provider totals.
CREATE FUNCTION public.flow_seo_topic_path(topic_kind text, topic_name text)
RETURNS text LANGUAGE sql IMMUTABLE STRICT
SET search_path = pg_catalog, public, pg_temp AS $$
  SELECT '/catalog?' || $1 || '=' || coalesce(string_agg(
    CASE WHEN n BETWEEN 48 AND 57 OR n BETWEEN 65 AND 90
           OR n BETWEEN 97 AND 122 OR n IN (45,46,95,126)
         THEN chr(n) ELSE '%' || upper(lpad(to_hex(n),2,'0')) END,
    '' ORDER BY pos), '')
  FROM (SELECT convert_to($2,'UTF8') AS bytes) raw
  CROSS JOIN LATERAL generate_series(0,octet_length(raw.bytes)-1) AS i(pos)
  CROSS JOIN LATERAL (SELECT get_byte(raw.bytes,i.pos) AS n) octet
$$;

-- Invoker rights only. Match SEO-TAXONOMY-01's live anonymous oldest first
-- page: five published BASIC books among its first twenty visible cards.
-- The projection is an accelerator, never the publication authority.
CREATE FUNCTION public.flow_seo_topic_live(topic_kind text, topic_name text)
RETURNS boolean LANGUAGE sql STABLE STRICT
SET search_path = pg_catalog, public, pg_temp AS $$
  SELECT CASE WHEN EXISTS (
      SELECT 1 FROM public.public_catalog_facets
      WHERE kind=$1 AND name=$2 AND reference_count>=5
    ) THEN (
      SELECT count(*)>=5 FROM (
        SELECT b.id FROM public.books b
        WHERE b.visibility='public' AND b.visibility_status='active'
          AND b.access_level='basic' AND b.lifecycle_status<>'pending_deletion'
          AND NOT b.admin_hold AND NOT b.is_deleted
          AND (($1='genre' AND b.genres @> ARRAY[$2])
            OR ($1='tag' AND b.tags @> ARRAY[$2])
            OR ($1='fandom' AND b.fandoms @> ARRAY[$2]))
        ORDER BY b.id LIMIT 20
      ) page
      WHERE EXISTS (
        SELECT 1 FROM public.chapters c
        JOIN public.chapter_publications p ON p.chapter_id=c.id
        JOIN public.chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
        WHERE c.book_id=page.id AND c.visibility='public' AND NOT c.admin_hold
          AND NOT c.is_deleted
          AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
      )
    ) ELSE false END
$$;

CREATE TABLE flow_seo_topic_pages (
  source_id bigint NOT NULL,
  day date NOT NULL,
  snapshot_at timestamptz NOT NULL,
  topic_kind text NOT NULL CHECK(topic_kind IN ('genre','tag','fandom')),
  topic_name text NOT NULL CHECK(length(topic_name) BETWEEN 1 AND 200 AND topic_name !~ '[[:cntrl:],]'),
  path text NOT NULL CHECK(octet_length(path)<=2416 AND path=public.flow_seo_topic_path(topic_kind,topic_name)),
  clicks bigint NOT NULL CHECK(clicks BETWEEN 0 AND 1000000000000),
  impressions bigint NOT NULL CHECK(impressions BETWEEN clicks AND 1000000000000),
  position double precision CHECK(position BETWEEN 0 AND 1000000000),
  PRIMARY KEY(source_id,day,path),
  FOREIGN KEY(source_id,day) REFERENCES flow_seo_daily(source_id,day) ON DELETE CASCADE
);
CREATE INDEX flow_seo_topic_page_report ON flow_seo_topic_pages(source_id,path,day);
