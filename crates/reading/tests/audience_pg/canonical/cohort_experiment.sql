-- The caller requests exactly one book; eligibility is required in the result.
firsts AS (
    SELECT user_id,min(day) AS day FROM facts WHERE verified GROUP BY user_id
), cohorts AS (
    SELECT f.* FROM firsts f CROSS JOIN limits l WHERE f.day>=l.cohort_from
), days AS (
    SELECT DISTINCT user_id,day FROM facts WHERE verified
), horizons(horizon) AS (
    VALUES (1),(7),(30)
), quality AS (
    SELECT count(*) FILTER(WHERE NOT verified) AS unmatched FROM facts
)
SELECT h.horizon,
    count(f.user_id) FILTER(WHERE f.day+h.horizon<l.cutoff) AS mature,
    count(f.user_id) FILTER(WHERE f.day+h.horizon<l.cutoff AND d.user_id IS NOT NULL) AS returned,
    q.unmatched
FROM eligible b CROSS JOIN limits l CROSS JOIN horizons h CROSS JOIN quality q
LEFT JOIN cohorts f ON true
LEFT JOIN days d ON d.user_id=f.user_id AND d.day=f.day+h.horizon
GROUP BY h.horizon,q.unmatched ORDER BY h.horizon
