,
ordered_facts AS (
    SELECT occurred_at,
        lag(occurred_at) OVER(PARTITION BY user_id ORDER BY occurred_at,kind) AS previous_at
    FROM evidence
), classified AS (
    SELECT occurred_at,
        CASE
            WHEN previous_at IS NULL AND occurred_at <
                (SELECT min(from_at) FROM periods)+make_interval(secs=>$2::double precision)
                THEN 2
            WHEN previous_at IS NULL OR occurred_at-previous_at >=
                make_interval(secs=>$2::double precision)
                THEN 0
            ELSE 1
        END AS class
    FROM ordered_facts
)
SELECT p.ordinal,
    to_char(p.at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS measured_at_utc,
    to_char(p.from_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS from_utc,
    to_char(p.until_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS until_utc,
    count(c.occurred_at) AS facts,
    count(*) FILTER(WHERE c.class=0) AS observed_starts,
    count(*) FILTER(WHERE c.class=1) AS continued_facts,
    count(*) FILTER(WHERE c.class=2) AS boundary_unknown
FROM periods p LEFT JOIN classified c
    ON c.occurred_at>=p.from_at AND c.occurred_at<p.until_at
GROUP BY p.ordinal,p.from_at,p.until_at,p.at ORDER BY p.ordinal
