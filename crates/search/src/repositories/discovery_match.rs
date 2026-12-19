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
          ))"
    };
}

pub(super) use discovery_match;
