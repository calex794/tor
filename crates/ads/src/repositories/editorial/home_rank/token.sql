WITH edges AS (
 SELECT starts_at AS edge FROM public.editorial_campaigns
 WHERE slot='home_promo_strip' AND status='active'
 UNION ALL
 SELECT ends_at FROM public.editorial_campaigns
 WHERE slot='home_promo_strip' AND status='active'
)
SELECT e.revision,floor(extract(epoch FROM now())*1000000)::bigint,
 least(
   ((floor((extract(epoch FROM now())-900)/3600)+1)*3600+900)*1000000,
   coalesce((SELECT min(extract(epoch FROM edge)*1000000)
             FROM edges WHERE edge>now()), 'Infinity'::numeric)
 )::bigint
FROM public.home_rank_probe_epoch e WHERE e.singleton
