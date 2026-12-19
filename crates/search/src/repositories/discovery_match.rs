//! Shared SQL predicate for quick suggestions and every catalogue page/count.
//! All terms are bound; keep the indexed expressions identical to the existing
//! F-03 title/author vector and S019 public-title trigram expression.

macro_rules! discovery_match {
    () => {
        "((to_tsvector('simple'::regconfig, translate(lower(normalize(title, NFKC)), 'ё', 'е')) ||
           to_tsvector('simple'::regconfig, translate(lower(normalize(author_name, NFKC)), 'ё', 'е')))
          @@ CASE WHEN char_length(btrim($1::text)) < 2
             THEN plainto_tsquery('simple'::regconfig, translate(lower(normalize($1::text, NFKC)), 'ё', 'е'))
             ELSE COALESCE((
               SELECT string_agg(quote_literal(lexeme) || ':*', ' & ')
               FROM unnest(tsvector_to_array(to_tsvector('simple'::regconfig,
                   translate(lower(normalize($1::text, NFKC)), 'ё', 'е')))) AS terms(lexeme)
             ), '')::tsquery END
          OR (
            $1::text ~ '[[:alnum:]]{3}' AND
            book_registration_public_title_text(title,original_title,alt_titles)
              LIKE ('%' || replace(replace(replace(
                  translate(lower($1::text), 'ё', 'е'), '!', '!!'), '%', '!%'), '_', '!_') || '%')
              ESCAPE '!'
          )
          OR (char_length(btrim($1::text))>=3 AND books.owner_user_id IN (
            SELECT u.id FROM users u LEFT JOIN account_settings a ON a.user_id=u.id
            WHERE u.account_state='active' AND
              (a.handle=lower(ltrim(btrim($1::text),'@')) OR
               (strpos(lower(u.display_name),u.email_normalized)=0
                AND lower(u.display_name)=lower(btrim($1::text))))
          )))"
    };
}

pub(super) use discovery_match;

// Fixed priority, no global score table or statistics dependency.
macro_rules! relevance_rank {
    () => {
        "CASE
          WHEN $1::text = '' THEN 4
          WHEN translate(lower(normalize(title, NFKC)), 'ё', 'е') =
               translate(lower(normalize($1::text, NFKC)), 'ё', 'е') THEN 0
          WHEN starts_with(translate(lower(normalize(title, NFKC)), 'ё', 'е'),
                           translate(lower(normalize($1::text, NFKC)), 'ё', 'е')) THEN 1
          WHEN to_tsvector('simple'::regconfig, translate(lower(normalize(title, NFKC)), 'ё', 'е'))
               @@ plainto_tsquery('simple'::regconfig, translate(lower(normalize($1::text, NFKC)), 'ё', 'е')) THEN 2
          WHEN $1::text ~ '[[:alnum:]]{3}' AND
               book_registration_public_title_text(title,original_title,alt_titles)
               LIKE ('%' || replace(replace(replace(
                   translate(lower($1::text), 'ё', 'е'), '!', '!!'), '%', '!%'), '_', '!_') || '%')
               ESCAPE '!' THEN 3
          ELSE 4 END"
    };
}

pub(super) use relevance_rank;

// Same rank/keyset contract in both directions. The first bind is always q.
macro_rules! relevance_page {
    ($cmp:literal, $direction:literal) => {
        concat!(
            "WITH ranked AS (
             SELECT id,title,target_language,author_name,genres,tags,fandoms,(",
            relevance_rank!(),
            ")::text AS sort_key FROM books
             WHERE visibility='public' AND visibility_status='active'
               AND access_level='basic' AND lifecycle_status<>'pending_deletion'
               AND NOT admin_hold AND NOT is_deleted
               AND ($1::text = '' OR ",
            discovery_match!(),
            ")
               AND ($5::text IS NULL OR target_language=$5)
               AND ($6::text IS NULL OR genres @> ARRAY[$6::text])
               AND ($7::text IS NULL OR tags @> ARRAY[$7::text])
               AND ($8::text IS NULL OR fandoms @> ARRAY[$8::text])
             )
             SELECT * FROM ranked
             WHERE ($2::text IS NULL OR (sort_key,id) ",
            $cmp,
            " ($2::text,$3::bigint))
             ORDER BY sort_key ",
            $direction,
            ",id ",
            $direction,
            " LIMIT $4"
        )
    };
}

pub(super) const RELEVANCE_FORWARD: &str = relevance_page!(">", "ASC");
pub(super) const RELEVANCE_BACKWARD: &str = relevance_page!("<", "DESC");

pub(super) const RELEVANCE_CURSOR: &str = concat!(
    "SELECT (",
    relevance_rank!(),
    ")::text FROM books WHERE id=$2 AND visibility='public'
     AND visibility_status='active' AND access_level='basic'
     AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted"
);
