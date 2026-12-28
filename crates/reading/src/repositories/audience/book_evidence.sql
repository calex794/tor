SELECT r.book_id,p.ordinal,b.id IS NOT NULL AS eligible,
    count(*) FILTER(WHERE e.kind=0 AND e.verified) AS starts,
    count(*) FILTER(WHERE e.kind=1 AND e.verified) AS chapter_completions,
    count(*) FILTER(WHERE NOT e.verified) AS unmatched
FROM requested r CROSS JOIN periods p LEFT JOIN eligible b ON b.id=r.book_id
LEFT JOIN evidence e ON e.book_id=r.book_id
    AND e.occurred_at>=p.from_at AND e.occurred_at<p.until_at
GROUP BY r.book_id,p.ordinal,b.id ORDER BY r.book_id,p.ordinal
