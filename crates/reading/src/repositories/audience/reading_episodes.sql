,
ordered_facts AS (
    SELECT occurred_at,kind,book_id,chapter_id,
        lag(occurred_at) OVER w AS previous_at,
        lag(occurred_at,2) OVER w AS before_previous,
        lead(occurred_at) OVER w AS after_current,
        lag(kind) OVER w AS previous_kind,
        lag(book_id) OVER w AS previous_book,
        lag(chapter_id) OVER w AS previous_chapter
    FROM evidence
    WINDOW w AS (PARTITION BY user_id ORDER BY occurred_at,kind,chapter_id)
), public_order AS NOT MATERIALIZED (
    SELECT c.id,c.book_id,COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296) AS position_key
    FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
    WHERE c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
      AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
), classified AS MATERIALIZED (
    SELECT occurred_at,
        -- Count by the new start, including a completion across the period
        -- boundary. Tied timestamps at either end cannot prove adjacency.
        -- Only probe the current public reading order for qualifying pairs.
        CASE WHEN kind=0 AND previous_kind=1 AND book_id=previous_book
                  AND previous_at<occurred_at
                  AND occurred_at-previous_at<make_interval(secs=>$2::double precision)
                  AND before_previous IS DISTINCT FROM previous_at
                  AND after_current IS DISTINCT FROM occurred_at
             THEN (
                SELECT n.id=o.chapter_id
                FROM public_order c
                JOIN books b ON b.id=c.book_id
                JOIN public_order t ON t.id=o.chapter_id AND t.book_id=c.book_id
                JOIN public_order n ON n.book_id=c.book_id AND n.position_key>c.position_key
                WHERE c.id=o.previous_chapter AND c.book_id=o.book_id
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND NOT b.admin_hold AND NOT b.is_deleted
                ORDER BY n.position_key LIMIT 1
             )
        END AS next_chapter,
        CASE
            WHEN previous_at IS NULL AND occurred_at <
                (SELECT min(from_at) FROM periods)+make_interval(secs=>$2::double precision)
                THEN 2
            WHEN previous_at IS NULL OR occurred_at-previous_at >=
                make_interval(secs=>$2::double precision)
                THEN 0
            ELSE 1
        END AS class
    FROM ordered_facts o
)
SELECT p.ordinal,
    to_char(p.at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS measured_at_utc,
    to_char(p.from_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS from_utc,
    to_char(p.until_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS until_utc,
    count(c.occurred_at) AS facts,
    count(*) FILTER(WHERE c.class=0) AS observed_starts,
    count(*) FILTER(WHERE c.class=1) AS continued_facts,
    count(*) FILTER(WHERE c.class=2) AS boundary_unknown,
    count(c.next_chapter) AS comparable_pairs,
    count(*) FILTER(WHERE c.next_chapter) AS next_chapter_starts
FROM periods p LEFT JOIN classified c
    ON c.occurred_at>=p.from_at AND c.occurred_at<p.until_at
GROUP BY p.ordinal,p.from_at,p.until_at,p.at ORDER BY p.ordinal
