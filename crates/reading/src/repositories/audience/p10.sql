,
hashed AS (
    SELECT p.ordinal,hashint8extended(e.user_id,0::bigint) AS h
    FROM periods p JOIN evidence e
      ON e.occurred_at>=p.from_at AND e.occurred_at<p.until_at
),
register_maxima AS (
    SELECT ordinal,((h >> 54) & 1023)::integer AS idx,
        max(COALESCE(NULLIF(position('1' IN substring(h::bit(64)::text FROM 11)),0),55)) AS rank
    FROM hashed GROUP BY ordinal,idx
)
SELECT p.ordinal,ARRAY(
    SELECT COALESCE(m.rank,0)
    FROM generate_series(0,1023) AS slots(idx)
    LEFT JOIN register_maxima m ON m.ordinal=p.ordinal AND m.idx=slots.idx
    ORDER BY slots.idx
) AS ranks
FROM periods p ORDER BY p.ordinal
