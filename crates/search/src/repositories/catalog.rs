//! F-02: PostgreSQL keyset catalog. All predicates precede pagination.
//! Oldest and newest use fixed SQL, never a client-provided ORDER BY fragment.
use super::catalog_extras::CatalogScope;
use super::discovery_match::discovery_match;
use super::CatalogFacets;
use crate::domain::{CatalogSort, SearchBook, SearchError, SearchPage};
use sqlx::{postgres::{PgArguments, PgRow}, query::Query, PgPool, Postgres, Row};
use std::borrow::Cow;
use tokio::sync::Semaphore;

static ADVANCED_READS: Semaphore = Semaphore::const_new(4);

/// Keep anonymous indexed SQL unchanged. Signed queries bind a server-side
/// session digest and verify live A/Book state in the metadata SELECT itself.
/// This replacement only operates on checked-in SQL constants.
pub(super) fn scoped_sql(
    sql: &'static str,
    digest: Option<&[u8; 32]>,
    bind_index: usize,
) -> Cow<'static, str> {
    if digest.is_none() {
        return Cow::Borrowed(sql);
    }
    assert!(sql.contains("access_level='basic'"));
    let gate = format!(
        "(books.access_level='basic' OR EXISTS (
           SELECT 1 FROM sessions sess
           JOIN users acct ON acct.id=sess.user_id
           WHERE sess.token_hash=${bind_index}::bytea
             AND sess.revoked_at IS NULL AND sess.expires_at>now()
             AND acct.account_state='active'
             AND ((books.access_level='adult' AND acct.adult_enabled)
               OR (books.access_level='pro_adult' AND EXISTS (
                 SELECT 1 FROM user_level_grants g
                 WHERE g.user_id=acct.id AND g.level='pro_adult' AND g.is_active)))))"
    );
    Cow::Owned(sql.replacen("access_level='basic'", &gate, 1))
}

// The existing fast path stays unchanged. Expensive advanced predicates
// share a process limit and a database-side statement deadline.
pub(super) async fn fetch_catalog_rows(
    pool: &PgPool,
    query: Query<'_, Postgres, PgArguments>,
    scope: CatalogScope<'_>,
) -> Result<Vec<PgRow>, sqlx::Error> {
    if scope.extras.is_empty() {
        return query.fetch_all(pool).await;
    }
    let _permit = ADVANCED_READS.try_acquire().map_err(|_| sqlx::Error::PoolTimedOut)?;
    let mut tx = pool
        .begin_with(
            "BEGIN READ ONLY; SET LOCAL statement_timeout='500ms'; SET LOCAL lock_timeout='25ms'",
        )
        .await?;
    let rows = query.fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(rows)
}

const ASCENDING: &str = concat!(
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

// Keep the newest keyset identity near the SQL prefix for pg_stat_activity.
const DESCENDING: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($2::bigint = 0 OR id < $2)
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND ($4::text IS NULL OR target_language = $4)
  AND ($5::text IS NULL OR genres @> ARRAY[$5::text])
  AND ($6::text IS NULL OR tags @> ARRAY[$6::text])
  AND ($7::text IS NULL OR fandoms @> ARRAY[$7::text])
ORDER BY id DESC LIMIT $3"
);

pub(super) async fn read_page(
    pool: &PgPool,
    filters: CatalogFacets<'_>,
    after: i64,
    limit: usize,
    sort: CatalogSort,
    scope: CatalogScope<'_>,
) -> Result<SearchPage, SearchError> {
    let base = match sort {
        CatalogSort::Oldest => ASCENDING,
        CatalogSort::Newest => DESCENDING,
        _ => return Err(SearchError::Invalid),
    };
    let sql = scope.sql(base, 8);
    // scoped_sql combines static SQL with a fixed bind index; values stay bound.
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
        .bind(filters.term.trim())
        .bind(after)
        .bind(i64::try_from(limit + 1).map_err(|_| SearchError::Invalid)?)
        .bind(filters.language)
        .bind(filters.genre)
        .bind(filters.tag)
        .bind(filters.fandom);
    if let Some(digest) = scope.digest {
        query = query.bind(digest.as_slice());
    }
    if let Some(value) = scope.value() {
        query = query.bind(value);
    }
    let rows = fetch_catalog_rows(pool, query, scope)
        .await
        .map_err(|_| SearchError::Unavailable)?;

    let mut items = rows
        .into_iter()
        .map(|row| {
            let id: i64 = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
            Ok(SearchBook {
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
            })
        })
        .collect::<Result<Vec<_>, SearchError>>()?;
    let next_cursor = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|book| book.id.to_string())
    } else {
        None
    };
    Ok(SearchPage { items, next_cursor })
}

/// Exact count of the same public, non-held, non-deleted search projection.
/// This query is separate from the hot keyset path and must be opt-in.
const FILTERED_TOTAL: &str = concat!(
    "
SELECT COUNT(*) FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND ($2::text IS NULL OR target_language = $2)
  AND ($3::text IS NULL OR genres @> ARRAY[$3::text])
  AND ($4::text IS NULL OR tags @> ARRAY[$4::text])
  AND ($5::text IS NULL OR fandoms @> ARRAY[$5::text])"
);

pub(super) async fn count_filtered(
    pool: &PgPool,
    term: &str,
    language: Option<&str>,
    genre: Option<&str>,
    tag: Option<&str>,
    fandom: Option<&str>,
    scope: CatalogScope<'_>,
) -> Result<u64, SearchError> {
    // Exact, transactionally maintained public total for unfiltered pages.
    // Filtered totals still use the original SQL predicates, never estimates.
    if scope.digest.is_none() && scope.extras.is_empty()
        && term.trim().is_empty()
        && language.is_none()
        && genre.is_none()
        && tag.is_none()
        && fandom.is_none()
    {
        let count: i64 = sqlx::query_scalar(
            "SELECT visible_book_count FROM public_catalog_statistics WHERE singleton",
        )
        .fetch_one(pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        return u64::try_from(count).map_err(|_| SearchError::Unavailable);
    }
    let sql = scope.sql(FILTERED_TOTAL, 6);
    // scoped_sql combines static SQL with a fixed bind index; values stay bound.
    let mut query = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.into_owned()))
        .bind(term.trim())
        .bind(language)
        .bind(genre)
        .bind(tag)
        .bind(fandom);
    if let Some(digest) = scope.digest {
        query = query.bind(digest.as_slice());
    }
    if let Some(value) = scope.value() {
        query = query.bind(value);
    }
    let total: i64 = if scope.extras.is_empty() {
        query.fetch_one(pool).await.map_err(|_| SearchError::Unavailable)?
    } else {
        let _permit = ADVANCED_READS.try_acquire().map_err(|_| SearchError::Unavailable)?;
        let mut tx = pool.begin_with(
            "BEGIN READ ONLY; SET LOCAL statement_timeout='800ms'; SET LOCAL lock_timeout='25ms'",
        ).await.map_err(|_| SearchError::Unavailable)?;
        let total = query.fetch_one(&mut *tx).await.map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        total
    };
    u64::try_from(total).map_err(|_| SearchError::Unavailable)
}

/// One bounded aggregate for all contextual facet values.
pub(super) async fn facet_counts(
    pool: &PgPool,
    filters: CatalogFacets<'_>,
    scope: CatalogScope<'_>,
) -> Result<crate::domain::catalog_filters::CatalogFacetCounts, SearchError> {
    let mut tx = pool
        .begin_with(
            "BEGIN READ ONLY; SET LOCAL statement_timeout='200ms'; SET LOCAL lock_timeout='25ms'",
        )
        .await
        .map_err(|_| SearchError::Unavailable)?;
    let rows = if scope.digest.is_none()
        && scope.extras.is_empty()
        && filters.term.trim().is_empty()
        && filters.language.is_none()
        && filters.genre.is_none()
        && filters.tag.is_none()
        && filters.fandom.is_none()
    {
        sqlx::query("SELECT kind,name,reference_count::bigint AS n FROM public_catalog_facets
                     WHERE reference_count>0 ORDER BY kind,name LIMIT 300")
            .fetch_all(&mut *tx).await
    } else {
        let matching = scope.sql(FILTERED_TOTAL, 6).replacen(
            "SELECT COUNT(*) FROM books",
            "SELECT books.genres,books.tags,books.fandoms FROM books",
            1,
        );
        let sql = format!(
            "WITH counts AS (
                SELECT kind,name,count(*)::bigint AS n FROM ({matching}) matching
                CROSS JOIN LATERAL (
                    SELECT DISTINCT 'genre'::text AS kind,unnest(matching.genres) AS name
                    UNION ALL SELECT DISTINCT 'tag'::text,unnest(matching.tags)
                    UNION ALL SELECT DISTINCT 'fandom'::text,unnest(matching.fandoms)
                ) facet GROUP BY kind,name
             ), bounded AS (
                SELECT *,row_number() OVER(PARTITION BY kind ORDER BY name) AS rn FROM counts
             ) SELECT kind,name,n FROM bounded WHERE rn<=100"
        );
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(filters.term.trim())
            .bind(filters.language)
            .bind(filters.genre)
            .bind(filters.tag)
            .bind(filters.fandom);
        if let Some(digest) = scope.digest {
            query = query.bind(digest.as_slice());
        }
        if let Some(value) = scope.value() {
            query = query.bind(value);
        }
        query.fetch_all(&mut *tx).await
    }.map_err(|_| SearchError::Unavailable)?;
    tx.commit().await.map_err(|_| SearchError::Unavailable)?;
    rows.into_iter().map(|row| {
        let kind: String = row.try_get("kind").map_err(|_| SearchError::Unavailable)?;
        let name: String = row.try_get("name").map_err(|_| SearchError::Unavailable)?;
        let n: i64 = row.try_get("n").map_err(|_| SearchError::Unavailable)?;
        Ok((format!("{kind}:{name}"), u64::try_from(n).map_err(|_| SearchError::Unavailable)?))
    }).collect()
}

// F-02 parity with the NEwBOO catalogue: title/author use composite keysets.
// The extra id is the stable tie breaker for duplicate names.
const TITLE_ORDER: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms,lower(title) AS sort_key FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND ($2::text IS NULL OR (lower(title),id) > ($2::text,$3::bigint))
  AND ($5::text IS NULL OR target_language=$5)
  AND ($6::text IS NULL OR genres @> ARRAY[$6::text])
  AND ($7::text IS NULL OR tags @> ARRAY[$7::text])
  AND ($8::text IS NULL OR fandoms @> ARRAY[$8::text])
ORDER BY lower(title) ASC,id ASC LIMIT $4"
);

const AUTHOR_ORDER: &str = concat!(
    "
SELECT id,title,target_language,author_name,genres,tags,fandoms,lower(author_name) AS sort_key FROM books
WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND ($1::text = '' OR
       ",
    discovery_match!(),
    ")
  AND ($2::text IS NULL OR (lower(author_name),id) > ($2::text,$3::bigint))
  AND ($5::text IS NULL OR target_language=$5)
  AND ($6::text IS NULL OR genres @> ARRAY[$6::text])
  AND ($7::text IS NULL OR tags @> ARRAY[$7::text])
  AND ($8::text IS NULL OR fandoms @> ARRAY[$8::text])
ORDER BY lower(author_name) ASC,id ASC LIMIT $4"
);

const fn hex_nibble(byte: u8) -> Result<u8, SearchError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(SearchError::Invalid),
    }
}

/// The key is taken from PostgreSQL lower(...), not Rust Unicode lowercasing.
/// This keeps the cursor's collation consistent with ORDER BY in PostgreSQL.
pub(super) fn encode_lexical_cursor(sort: CatalogSort, key: &str, id: u64) -> String {
    let mut encoded = String::with_capacity(key.len() * 2 + 40);
    encoded.push_str(sort.as_str());
    encoded.push('.');
    for byte in key.bytes() {
        encoded.push(char::from(b"0123456789abcdef"[(byte >> 4) as usize]));
        encoded.push(char::from(b"0123456789abcdef"[(byte & 15) as usize]));
    }
    encoded.push('.');
    encoded.push_str(&id.to_string());
    encoded
}

pub(super) fn decode_lexical_cursor(
    raw: Option<&str>,
    sort: CatalogSort,
) -> Result<(Option<String>, i64), SearchError> {
    let Some(raw) = raw else {
        return Ok((None, 0));
    };
    if raw.len() > 2048 {
        return Err(SearchError::Invalid);
    }
    let mut parts = raw.split('.');
    let (Some(prefix), Some(hex), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(SearchError::Invalid);
    };
    if prefix != sort.as_str()
        || hex.len() % 2 != 0
        || id.is_empty()
        || id.starts_with('0')
        || !id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(SearchError::Invalid);
    }
    let id: i64 = id.parse().map_err(|_| SearchError::Invalid)?;
    if id <= 0 {
        return Err(SearchError::Invalid);
    }
    let mut decoded = Vec::with_capacity(hex.len() / 2);
    for digits in hex.as_bytes().as_chunks::<2>().0 {
        decoded.push((hex_nibble(digits[0])? << 4) | hex_nibble(digits[1])?);
    }
    // PostgreSQL text cannot represent an embedded NUL, even in valid UTF-8.
    if decoded.contains(&0) {
        return Err(SearchError::Invalid);
    }
    let key = String::from_utf8(decoded).map_err(|_| SearchError::Invalid)?;
    Ok((Some(key), id))
}

pub(super) async fn read_lexical_page(
    pool: &PgPool,
    filters: CatalogFacets<'_>,
    after: Option<&str>,
    limit: usize,
    sort: CatalogSort,
    scope: CatalogScope<'_>,
) -> Result<SearchPage, SearchError> {
    let base = match sort {
        CatalogSort::Title => TITLE_ORDER,
        CatalogSort::Author => AUTHOR_ORDER,
        CatalogSort::Relevance => super::discovery_match::RELEVANCE_FORWARD,
        _ => return Err(SearchError::Invalid),
    };
    let sql = scope.sql(base, 9);
    let (cursor_key, cursor_id) = decode_lexical_cursor(after, sort)?;
    // scoped_sql combines static SQL with a fixed bind index; values stay bound.
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
        .bind(filters.term.trim())
        .bind(cursor_key.as_deref())
        .bind(cursor_id)
        .bind(i64::try_from(limit + 1).map_err(|_| SearchError::Invalid)?)
        .bind(filters.language)
        .bind(filters.genre)
        .bind(filters.tag)
        .bind(filters.fandom);
    if let Some(digest) = scope.digest {
        query = query.bind(digest.as_slice());
    }
    if let Some(value) = scope.value() {
        query = query.bind(value);
    }
    let rows = fetch_catalog_rows(pool, query, scope)
        .await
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
            let key: String = row
                .try_get("sort_key")
                .map_err(|_| SearchError::Unavailable)?;
            Ok((book, key))
        })
        .collect::<Result<Vec<_>, SearchError>>()?;
    let next_cursor = if entries.len() > limit {
        entries.truncate(limit);
        entries
            .last()
            .map(|(book, key)| encode_lexical_cursor(sort, key, book.id))
    } else {
        None
    };
    Ok(SearchPage {
        items: entries.into_iter().map(|(book, _)| book).collect(),
        next_cursor,
    })
}

/// B-owned taxonomy options available only from published, unblocked books.
#[derive(Clone, Debug, Default)]
pub struct TaxonomyOptions {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub fandoms: Vec<String>,
}

pub(super) async fn taxonomy_options(pool: &PgPool) -> Result<TaxonomyOptions, SearchError> {
    // The migration maintains exact distinct-public-book references in the
    // SAME transaction as every publication, hold, deletion and facet change.
    // No stale TTL, pg_class estimates, or per-request scans of all books.
    const SQL: &str = "
        SELECT 'genre' AS kind, name FROM (
            SELECT name FROM public_catalog_facets
            WHERE kind='genre' AND reference_count>0
            ORDER BY name LIMIT 100
        ) g
        UNION ALL
        SELECT 'tag' AS kind, name FROM (
            SELECT name FROM public_catalog_facets
            WHERE kind='tag' AND reference_count>0
            ORDER BY name LIMIT 100
        ) t
        UNION ALL
        SELECT 'fandom' AS kind, name FROM (
            SELECT name FROM public_catalog_facets
            WHERE kind='fandom' AND reference_count>0
            ORDER BY name LIMIT 100
        ) f";

    let rows = sqlx::query(SQL)
        .fetch_all(pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
    let mut result = TaxonomyOptions::default();
    for row in rows {
        let kind: String = row.try_get("kind").map_err(|_| SearchError::Unavailable)?;
        let label: String = row.try_get("name").map_err(|_| SearchError::Unavailable)?;
        match kind.as_str() {
            "genre" => result.genres.push(label),
            "tag" => result.tags.push(label),
            "fandom" => result.fandoms.push(label),
            _ => return Err(SearchError::Unavailable),
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_cursor_rejects_nul_and_preserves_valid_keys() {
        for sort in [CatalogSort::Title, CatalogSort::Author] {
            for key in ["\0", "\0a", "a\0", "a\0b", "я\0书"] {
                let cursor = encode_lexical_cursor(sort, key, 1);
                assert_eq!(
                    decode_lexical_cursor(Some(&cursor), sort),
                    Err(SearchError::Invalid)
                );
            }
            for key in ["", "a", "Жюль", "书", "a\tb", "é"] {
                let cursor = encode_lexical_cursor(sort, key, 1);
                assert_eq!(
                    decode_lexical_cursor(Some(&cursor), sort),
                    Ok((Some(key.to_owned()), 1))
                );
            }
        }
    }

    #[test]
    fn cursor_hex_is_const_and_lowercase_only() {
        const VALUES: [Result<u8, SearchError>; 4] = [
            hex_nibble(b'0'),
            hex_nibble(b'9'),
            hex_nibble(b'a'),
            hex_nibble(b'f'),
        ];
        const INVALID: [Result<u8, SearchError>; 4] = [
            hex_nibble(b'A'),
            hex_nibble(b'g'),
            hex_nibble(b'/'),
            hex_nibble(255),
        ];
        assert_eq!(VALUES, [Ok(0), Ok(9), Ok(10), Ok(15)]);
        assert_eq!(INVALID, [Err(SearchError::Invalid); 4]);
    }
}
