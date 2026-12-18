-- CLIENT-PERF-06/08/09. Disposable CI, no DDL or extra privileges.
BEGIN;
INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
SELECT 7300000+n,'ci:client-perf-session:'||n,'ru',
       'Клиентперфмасштаб '||n,'public','basic'
FROM generate_series(1,1000) n;

WITH fixture AS (
  SELECT n,m,7300000+n AS book_id,730100000+n*1000+m AS chapter_id
  FROM generate_series(1,1000) n
  CROSS JOIN LATERAL generate_series(1,CASE WHEN n=1 THEN 100 ELSE 1 END) m
)
INSERT INTO chapters(id,book_id,chapter_no,title,visibility,access_level,price_amount)
SELECT chapter_id,book_id,m,'CLIENT-PERF chapter '||m,'public','free',0
FROM fixture;

WITH fixture AS (
  SELECT n,m,730100000+n*1000+m AS chapter_id,
         'CLIENT-PERF-SESSION-'||m||'-BEGIN ' AS prefix,
         ' CLIENT-PERF-SESSION-'||m||'-END' AS suffix
  FROM generate_series(1,1000) n
  CROSS JOIN LATERAL generate_series(1,CASE WHEN n=1 THEN 100 ELSE 1 END) m
)
INSERT INTO chapter_versions(id,chapter_id,version_no,body_markdown)
SELECT chapter_id,chapter_id,1,
       CASE WHEN n=1 THEN prefix ||
         left(repeat('Абзац для чтения 😀 ' || repeat('слово ',25) || E'\n\n',200),
              20000-char_length(prefix)-char_length(suffix)) || suffix
       ELSE 'CLIENT-PERF catalogue chapter.' END
FROM fixture;

WITH fixture AS (
  SELECT 730100000+n*1000+m AS chapter_id
  FROM generate_series(1,1000) n
  CROSS JOIN LATERAL generate_series(1,CASE WHEN n=1 THEN 100 ELSE 1 END) m
)
INSERT INTO chapter_publications(chapter_id,version_id)
SELECT chapter_id,chapter_id FROM fixture;
COMMIT;

SELECT count(*) FROM books WHERE id BETWEEN 7300001 AND 7301000 AND visibility='public';
SELECT count(*),min(char_length(v.body_markdown)),max(char_length(v.body_markdown))
FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
WHERE c.book_id=7300001 AND c.visibility='public' AND c.access_level='free';
SELECT count(*) FROM chapters WHERE book_id BETWEEN 7300001 AND 7301000 AND visibility='public';
