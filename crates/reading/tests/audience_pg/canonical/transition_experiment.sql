-- Test-only directional first-completion transitions, not a production recommender.
-- The supplied set is the complete synthetic catalogue, including hidden books.
-- Do not remove hidden intermediates or ambiguous/incomplete evidence before ordering.
gaps AS (
    SELECT DISTINCT user_id FROM facts WHERE NOT verified
), firsts AS (
    SELECT user_id,book_id,min(completed_at) AS occurred_at
    FROM facts f WHERE verified AND NOT EXISTS (
        SELECT 1 FROM gaps g WHERE g.user_id=f.user_id
    ) GROUP BY user_id,book_id
), in_window AS (
    SELECT f.*,count(*) OVER(PARTITION BY user_id,occurred_at) AS simultaneous
    FROM firsts f CROSS JOIN limits l
    WHERE f.occurred_at >= (l.cohort_from::timestamp AT TIME ZONE 'UTC')
), ordered AS (
    SELECT *,lag(book_id) OVER w AS seed,
        lag(occurred_at) OVER w AS previous_at,
        lag(simultaneous) OVER w AS previous_simultaneous
    FROM in_window
    WINDOW w AS (PARTITION BY user_id ORDER BY occurred_at,book_id)
), weights AS (
    SELECT o.seed,o.book_id,count(DISTINCT o.user_id) AS support,
        sum(CASE WHEN o.occurred_at-o.previous_at<=interval '30 minutes'
                 THEN 700 ELSE 210 END) AS weight
    FROM ordered o JOIN eligible a ON a.id=o.seed JOIN eligible b ON b.id=o.book_id
    WHERE o.seed<>o.book_id AND o.simultaneous=1 AND o.previous_simultaneous=1
      AND o.occurred_at>o.previous_at
      AND o.occurred_at-o.previous_at<=interval '6 hours'
    GROUP BY o.seed,o.book_id HAVING count(DISTINCT o.user_id)>=2
), ranked AS (
    SELECT *,row_number() OVER(PARTITION BY seed ORDER BY weight DESC,book_id) AS position,
        max(weight) OVER(PARTITION BY seed) AS maximum
    FROM weights
)
SELECT seed,book_id,support,weight,GREATEST(1,weight*1000/maximum) AS score
FROM ranked WHERE position<=20 ORDER BY seed,book_id
