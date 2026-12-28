'use strict';
// Dedicated CI only. Numeric query identifiers, resource counters, and
// actual schema relation names; never print SQL text, literals, or plans.
function report(sql) {
  const rows=sql(String.raw`
    WITH statements AS MATERIALIZED (
      SELECT s.* FROM public.pg_stat_statements s
      WHERE s.userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app')
        AND s.dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
        AND s.toplevel
    ), ranked AS (
      SELECT *, row_number() OVER (ORDER BY total_exec_time DESC,queryid) AS total_rank,
        row_number() OVER (ORDER BY max_exec_time DESC,queryid) AS max_rank,
        row_number() OVER (ORDER BY shared_blks_read DESC,queryid) AS read_rank
      FROM statements
    ), top AS (
      SELECT * FROM ranked WHERE total_rank<=12 OR max_rank<=8 OR read_rank<=5
    )
    SELECT coalesce(json_agg(json_build_object(
      'queryId',t.queryid::text,'calls',t.calls,
      'totalMs',round(t.total_exec_time::numeric,2),
      'meanMs',round(t.mean_exec_time::numeric,2),
      'maxMs',round(t.max_exec_time::numeric,2),
      'sharedRead',t.shared_blks_read,'sharedHit',t.shared_blks_hit,
      'tempRead',t.temp_blks_read,'tempWritten',t.temp_blks_written,
      'rows',t.rows,'relations',coalesce((
        SELECT array_agg(relname ORDER BY relname) FROM (
          SELECT DISTINCT c.relname::text AS relname
          FROM regexp_matches(lower(t.query),
             '\m(?:from|join|update|into)\s+(?:public\.)?([a-z_][a-z0-9_]*)','g') AS m(parts)
          JOIN pg_class c ON c.relname=(m.parts)[1]
          JOIN pg_namespace n ON n.oid=c.relnamespace AND n.nspname='public'
          WHERE c.relkind IN ('r','p','v','m')
          ORDER BY 1 LIMIT 12
        ) named
      ),ARRAY[]::text[])) ORDER BY t.total_rank),'[]'::json)
    FROM top t`,'tor_ci');
  const results=JSON.parse(rows);
  for (const result of results) console.log('FLOW_V3_SQL_PROFILE',JSON.stringify(result));
  console.log('FLOW_V3_SQL_PROFILE_DONE entries='+results.length);
}
module.exports={report};
