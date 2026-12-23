,
hashed AS (
    SELECT p.ordinal,hashint8extended(e.user_id,0::bigint) AS h
    FROM periods p JOIN evidence e
      ON e.occurred_at>=p.from_at AND e.occurred_at<p.until_at
),
register_maxima AS (
    SELECT ordinal,(h & ((1::bigint << $2::integer) - 1))::integer AS idx,
        max(COALESCE(NULLIF(position('1' IN substring(h::bit(64)::text FROM 1 FOR (64 - $2::integer))),0),65 - $2::integer)) AS rank
    FROM hashed GROUP BY ordinal,idx
)
SELECT p.ordinal,ARRAY(
    SELECT COALESCE(m.rank,0)
    FROM generate_series(0,(1 << $2::integer) - 1) AS slots(idx)
    LEFT JOIN register_maxima m ON m.ordinal=p.ordinal AND m.idx=slots.idx
    ORDER BY slots.idx
) AS ranks
FROM periods p ORDER BY p.ordinal
