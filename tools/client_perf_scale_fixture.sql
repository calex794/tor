-- CLIENT-PERF fixture: disposable CI only; never execute against production.
BEGIN;
CREATE TEMP TABLE client_perf_cases (
  book_id bigint PRIMARY KEY, first_id bigint NOT NULL, count integer NOT NULL,
  text_chars integer NOT NULL
) ON COMMIT DROP;
INSERT INTO client_perf_cases VALUES
  (7100001,710020000,100,1000),
  (7100002,710040000,1000,10000),
  (7100003,710060000,5000,25000),
  (7100004,710080000,10000,50000);

INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
SELECT book_id,'ci:client-perf:' || book_id,'ru','CLIENT-PERF ' || count,'public','basic'
FROM client_perf_cases;

INSERT INTO chapters(id,book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT first_id + n, book_id, n,
       CASE WHEN n > count THEN 'HIDDEN-PERF-DRAFT'
            ELSE 'Глава ' || n || ' — испытание ' || repeat('длинное название ', n % 5) END,
       CASE WHEN n > count THEN 'draft' ELSE 'public' END,
       CASE WHEN n <= count AND n <> count/2 AND n % 97 = 0 THEN 'paid' ELSE 'free' END,
       CASE WHEN n <= count AND n <> count/2 AND n % 97 = 0 THEN 250 ELSE 0 END
FROM client_perf_cases CROSS JOIN LATERAL generate_series(1,count+1) n;

INSERT INTO chapter_versions(id,chapter_id,version_no,body_markdown)
SELECT first_id+n,first_id+n,1,
       CASE WHEN n > count THEN 'HIDDEN-PERF-DRAFT-BODY'
            WHEN n = count/2 THEN
              'CLIENT-PERF-START ' ||
              left(repeat('Абзац текст 😀 ' || repeat('слово ',50) || E'\n\n',200),
                   text_chars - char_length('CLIENT-PERF-START  CLIENT-PERF-END')) ||
              ' CLIENT-PERF-END'
            WHEN n % 97 = 0 THEN 'PRIVATE-PERF-PAID-BODY'
            ELSE 'CLIENT-PERF fixture chapter.' END
FROM client_perf_cases CROSS JOIN LATERAL generate_series(1,count+1) n;

INSERT INTO chapter_publications(chapter_id,version_id)
SELECT first_id+n,first_id+n
FROM client_perf_cases CROSS JOIN LATERAL generate_series(1,count+1) n;

DO $$
BEGIN
  IF EXISTS (
    SELECT 1 FROM client_perf_cases f JOIN chapter_versions v ON v.id=f.first_id+f.count/2
    WHERE char_length(v.body_markdown) <> f.text_chars
  ) THEN RAISE EXCEPTION 'client perf chapter length mismatch'; END IF;
END $$;
COMMIT;
