-- Only known, currently eligible public labels survive provider URL decoding.
-- This statement shares the fenced day replacement transaction with books.
INSERT INTO flow_seo_topic_pages(source_id,day,snapshot_at,path,topic_kind,topic_name,clicks,impressions,position)
SELECT $1,$2::text::date,d.measured_at,p.path,p.topic_kind,p.topic_name,p.clicks,p.impressions,p.position
FROM jsonb_to_recordset($3::text::jsonb) p(
  path text,topic_kind text,topic_name text,clicks bigint,impressions bigint,position double precision
)
JOIN public_catalog_facets f ON f.kind=p.topic_kind AND f.name=p.topic_name AND f.reference_count>=5
JOIN flow_seo_daily d ON d.source_id=$1 AND d.day=$2::text::date
WHERE public.flow_seo_topic_live(p.topic_kind,p.topic_name)
