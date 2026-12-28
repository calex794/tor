//! B-18: previous/next catalog pages without OFFSET or client cursor stacks.
//! Visibility and bound facets are identical to the public F-02 search.
//! A "before" request runs the reverse indexed keyset, then restores display order.
use super::discovery_match::discovery_match;
use super::{catalog, catalog_age::CatalogScope, CatalogFacets, PgSearch};
use crate::domain::{normalize_genre, validate_browse, CatalogSort, SearchBook, SearchError};
use sqlx::{PgPool, Row};

pub struct CatalogWindow {
    pub items: Vec<SearchBook>,
    pub next_cursor: Option<String>,
    pub previous_cursor: Option<String>,
}

impl PgSearch {
    /// Browser-only navigation. The public JSON API retains its old shape.
    /// Each request reads at most limit+1 books; no OFFSET and no cursor trail.
    pub async fn browse_catalog_page(
        &self,
        facets: CatalogFacets<'_>,
        after: Option<&str>,
        before: Option<&str>,
        limit: usize,
        sort: Option<&str>,
    ) -> Result<CatalogWindow, SearchError> {
        if after.is_some() && before.is_some() {
            return Err(SearchError::Invalid);
        }
        let order = CatalogSort::parse(sort)?;
        if let Some(anchor) = before {
            return read_previous_page(
                &self.pool,
                facets,
                anchor,
                limit,
                order,
                self.catalog_scope(),
            )
            .await;
        }
        let page = self.search_catalog(facets, after, limit, sort).await?;
        let previous_cursor = if after.is_some() {
            match page.items.first() {
                Some(first) => Some(
                    cursor_for_book(
                        &self.pool,
                        first,
                        order,
                        self.viewer_digest.as_ref(),
                        facets.term,
                    )
                    .await?,
                ),
                None => None,
            }
        } else {
            None
        };
        Ok(CatalogWindow {
            items: page.items,
            next_cursor: page.next_cursor,
            previous_cursor,
        })
    }
}

/// The lexical key must be PostgreSQL lower(), not Rust's Unicode lower().
async fn cursor_for_book(
    pool: &PgPool,
    first: &SearchBook,
    sort: CatalogSort,
    digest: Option<&[u8; 32]>,
    term: &str,
) -> Result<String, SearchError> {
    match sort {
        CatalogSort::Oldest | CatalogSort::Newest => Ok(first.id.to_string()),
        CatalogSort::Relevance => {
            let query_sql =
                catalog::scoped_sql(super::discovery_match::RELEVANCE_CURSOR, digest, 3);
            // The same server-owned rank expression generates the page key.
            let mut query = sqlx::query_scalar(sqlx::AssertSqlSafe(query_sql.into_owned()))
                .bind(term.trim())
                .bind(i64::try_from(first.id).map_err(|_| SearchError::Unavailable)?);
            if let Some(digest) = digest {
                query = query.bind(digest.as_slice());
            }
            let key: String = query
                .fetch_one(pool)
                .await
                .map_err(|_| SearchError::Unavailable)?;
            Ok(catalog::encode_lexical_cursor(sort, &key, first.id))
        }
        CatalogSort::Title | CatalogSort::Author => {
            let sql = if sort == CatalogSort::Title {
                "SELECT lower(title) FROM books WHERE id=$1 AND visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted"
            } else {
                "SELECT lower(author_name) FROM books WHERE id=$1 AND visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted"
            };
            let query_sql = catalog::scoped_sql(sql, digest, 2);
            // scoped_sql combines static SQL with a fixed bind index; values stay bound.
            let mut query = sqlx::query_scalar(sqlx::AssertSqlSafe(query_sql.into_owned()))
                .bind(i64::try_from(first.id).map_err(|_| SearchError::Unavailable)?);
            if let Some(digest) = digest {
                query = query.bind(digest.as_slice());
            }
            let key: String = query
                .fetch_one(pool)
                .await
                .map_err(|_| SearchError::Unavailable)?;
            Ok(catalog::encode_lexical_cursor(sort, &key, first.id))
        }
    }
}

const PREVIOUS_OLDEST: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND id < $2
  AND ($4::text IS NULL OR target_language = $4)
  AND ($5::text IS NULL OR genres @> ARRAY[$5::text])
  AND ($6::text IS NULL OR tags @> ARRAY[$6::text])
  AND ($7::text IS NULL OR fandoms @> ARRAY[$7::text])
ORDER BY id DESC LIMIT $3"
);

const PREVIOUS_NEWEST: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND id > $2
  AND ($4::text IS NULL OR target_language = $4)
  AND ($5::text IS NULL OR genres @> ARRAY[$5::text])
  AND ($6::text IS NULL OR tags @> ARRAY[$6::text])
  AND ($7::text IS NULL OR fandoms @> ARRAY[$7::text])
ORDER BY id ASC LIMIT $3"
);

const PREVIOUS_TITLE: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms,lower(title) AS sort_key FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND (lower(title),id) < ($2::text,$3::bigint)
  AND ($5::text IS NULL OR target_language=$5)
  AND ($6::text IS NULL OR genres @> ARRAY[$6::text])
  AND ($7::text IS NULL OR tags @> ARRAY[$7::text])
  AND ($8::text IS NULL OR fandoms @> ARRAY[$8::text])
ORDER BY lower(title) DESC,id DESC LIMIT $4"
);

const PREVIOUS_AUTHOR: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms,lower(author_name) AS sort_key FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND (lower(author_name),id) < ($2::text,$3::bigint)
  AND ($5::text IS NULL OR target_language=$5)
  AND ($6::text IS NULL OR genres @> ARRAY[$6::text])
  AND ($7::text IS NULL OR tags @> ARRAY[$7::text])
  AND ($8::text IS NULL OR fandoms @> ARRAY[$8::text])
ORDER BY lower(author_name) DESC,id DESC LIMIT $4"
);

async fn read_previous_page(
    pool: &PgPool,
    filters: CatalogFacets<'_>,
    before: &str,
    limit: usize,
    sort: CatalogSort,
    scope: CatalogScope<'_>,
) -> Result<CatalogWindow, SearchError> {
    let digest = scope.digest;
    let lexical = matches!(
        sort,
        CatalogSort::Title | CatalogSort::Author | CatalogSort::Relevance
    );
    let (_, language, genre) = validate_browse(
        filters.term,
        filters.language,
        filters.genre,
        if lexical { None } else { Some(before) },
        limit,
    )?;
    let tag = normalize_genre(filters.tag)?;
    let fandom = normalize_genre(filters.fandom)?;
    let size = i64::try_from(limit + 1).map_err(|_| SearchError::Invalid)?;
    let rows = (if lexical {
        let (key, id) = catalog::decode_lexical_cursor(Some(before), sort)?;
        let key = key.ok_or(SearchError::Invalid)?;
        let base = match sort {
            CatalogSort::Title => PREVIOUS_TITLE,
            CatalogSort::Author => PREVIOUS_AUTHOR,
            CatalogSort::Relevance => super::discovery_match::RELEVANCE_BACKWARD,
            _ => return Err(SearchError::Invalid),
        };
        let sql = scope.sql(base, 9);
        // scoped_sql combines static SQL with a fixed bind index; values stay bound.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
            .bind(filters.term.trim())
            .bind(key)
            .bind(id)
            .bind(size)
            .bind(language.as_deref())
            .bind(genre.as_deref())
            .bind(tag.as_deref())
            .bind(fandom.as_deref());
        if let Some(digest) = digest {
            query = query.bind(digest.as_slice());
        }
        if let Some(extra) = scope.extra_json {
            query = query.bind(extra);
        }
        super::catalog_age::catalog_fetch!(scope, pool, query, fetch_all)
    } else {
        let (id, _, _) = validate_browse(
            filters.term,
            filters.language,
            filters.genre,
            Some(before),
            limit,
        )?;
        let base = if sort == CatalogSort::Oldest {
            PREVIOUS_OLDEST
        } else {
            PREVIOUS_NEWEST
        };
        let sql = scope.sql(base, 8);
        // scoped_sql combines static SQL with a fixed bind index; values stay bound.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
            .bind(filters.term.trim())
            .bind(id)
            .bind(size)
            .bind(language.as_deref())
            .bind(genre.as_deref())
            .bind(tag.as_deref())
            .bind(fandom.as_deref());
        if let Some(digest) = digest {
            query = query.bind(digest.as_slice());
        }
        if let Some(extra) = scope.extra_json {
            query = query.bind(extra);
        }
        super::catalog_age::catalog_fetch!(scope, pool, query, fetch_all)
    })
    .map_err(|_| SearchError::Unavailable)?;
    let mut entries = rows
        .into_iter()
        .map(|row| {
            let id: i64 = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
            let book = SearchBook {
                id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                title: row.try_get("title").map_err(|_| SearchError::Unavailable)?,
                language: row
                    .try_get("target_language")
                    .map_err(|_| SearchError::Unavailable)?,
                author_name: row
                    .try_get("author_name")
                    .map_err(|_| SearchError::Unavailable)?,
                genres: row
                    .try_get("genres")
                    .map_err(|_| SearchError::Unavailable)?,
                tags: row.try_get("tags").map_err(|_| SearchError::Unavailable)?,
                fandoms: row
                    .try_get("fandoms")
                    .map_err(|_| SearchError::Unavailable)?,
            };
            let cursor = if lexical {
                let key: String = row
                    .try_get("sort_key")
                    .map_err(|_| SearchError::Unavailable)?;
                catalog::encode_lexical_cursor(sort, &key, book.id)
            } else {
                book.id.to_string()
            };
            Ok((book, cursor))
        })
        .collect::<Result<Vec<_>, SearchError>>()?;
    let has_more_before = entries.len() > limit;
    entries.truncate(limit);
    entries.reverse();
    let previous_cursor = if has_more_before {
        entries.first().map(|(_, cursor)| cursor.clone())
    } else {
        None
    };
    // "before" proves that a following page exists; the last book's cursor
    // takes the user forward again without a stored cursor history.
    let next_cursor = entries.last().map(|(_, cursor)| cursor.clone());
    Ok(CatalogWindow {
        items: entries.into_iter().map(|(book, _)| book).collect(),
        next_cursor,
        previous_cursor,
    })
}
