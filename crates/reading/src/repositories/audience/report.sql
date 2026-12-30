SELECT p.ordinal,
       to_char(p.at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS measured_at,
       to_char(p.from_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS from_utc,
       to_char(p.until_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS until_utc,
       count(*) FILTER(WHERE e.kind=0) AS starts,
       count(*) FILTER(WHERE e.kind=1) AS completions,
       count(DISTINCT e.user_id) AS unique_readers,
       count(DISTINCT e.user_id) FILTER(WHERE e.kind=0) AS unique_started,
       count(DISTINCT e.user_id) FILTER(WHERE e.kind=1) AS unique_completed
FROM periods p LEFT JOIN evidence e
  ON e.occurred_at>=p.from_at AND e.occurred_at<p.until_at
GROUP BY p.ordinal,p.from_at,p.until_at,p.at
ORDER BY p.ordinal
