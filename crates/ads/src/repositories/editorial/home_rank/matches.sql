-- Do not apply a ranking LIMIT to an incomplete interest set. At 4097
-- matches the caller discards the entire fast attempt and uses exact SQL.
-- Raw public rows are a superset of every actor-visible matching candidate.
SELECT id,(genres && $4::text[] OR tags && $5::text[] OR fandoms && $6::text[]) IS TRUE
FROM books
WHERE id>0 AND visibility='public' AND NOT admin_hold AND NOT is_deleted
  AND (genres && $1::text[] OR tags && $2::text[] OR fandoms && $3::text[])
LIMIT 4097
