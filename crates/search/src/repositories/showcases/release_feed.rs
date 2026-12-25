//! HOME-FEED-01: a paged timeline of live first-release facts, not a second publisher.
use super::{decode_book, PgShowcases, ReleaseDetails};
use crate::domain::{SearchBook, SearchError};
use sqlx::Row;

const PAGE_FACTS: usize = 24;
// A bounded, exact microsecond cursor. Seconds and subsecond remainder are
// converted separately, avoiding loss of precision in floating-point epochs.
const MAX_MICROS: i64 = 9_000_000_000_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReleaseFeedFilter {
    #[default]
    All,
    Saved,
    Reading,
}

impl ReleaseFeedFilter {
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Saved => "saved",
            Self::Reading => "reading",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "saved" => Some(Self::Saved),
            "reading" => Some(Self::Reading),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseFeedCursor {
    micros: i64,
    book_id: i64,
    chapter_id: i64,
}

impl ReleaseFeedCursor {
    fn new(micros: i64, book_id: i64, chapter_id: i64) -> Option<Self> {
        ((0..=MAX_MICROS).contains(&micros) && book_id > 0 && chapter_id > 0).then_some(Self {
            micros,
            book_id,
            chapter_id,
        })
    }

    pub fn parse(value: &str) -> Option<Self> {
        if value.len() > 58 || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let mut parts = value.split('.');
        let cursor = Self::new(
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        )?;
        parts.next().is_none().then_some(cursor)
    }

    pub fn token(self) -> String {
        format!("{}.{}.{}", self.micros, self.book_id, self.chapter_id)
    }
}

#[derive(Clone, Debug)]
pub struct ReleaseFeedFact {
    pub book: SearchBook,
    pub chapter: ReleaseDetails,
    pub released_at_micros: i64,
    pub reading: bool,
    pub saved: bool,
}

#[derive(Clone, Debug)]
pub struct ReleaseFeedPage {
    pub facts: Vec<ReleaseFeedFact>,
    pub next: Option<ReleaseFeedCursor>,
    pub authenticated: bool,
}

// The established ordered projection and live publication predicate are shared
// with R5. The personal filters precede LIMIT and resolve the actor within
// the same statement. No bodies, private IDs or entitlements are returned.
// Keep the chronological stream outermost for All; the correlated live
// check is evaluated before LIMIT, not on a pre-limited candidate set.
macro_rules! feed_bounds {
    () => {
        " AND f.released_at<=now()
              AND (f.released_at,f.book_id,f.chapter_id) <
                  (COALESCE(to_timestamp(($2::bigint / 1000000)::double precision)
                     + ($2::bigint % 1000000)::double precision * interval '1 microsecond',
                     'infinity'::timestamptz),$3::bigint,$4::bigint)
"
    };
}

macro_rules! all_release_source {
    () => {
        concat!(
            "FROM (SELECT f.book_id,f.chapter_id,f.released_at FROM public.home_release_facts f WHERE true",
            feed_bounds!(),
            " ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC OFFSET 0) f
JOIN LATERAL (SELECT 1 FROM books b ",
            authorized_release_live!(),
            " WHERE ",
            authorized_release_book!(),
            reader_filter!("$1"),
            " OFFSET 0) eligible ON true "
        )
    };
}

macro_rules! personal_release_source {
    () => {
        concat!(authorized_release!(reader_filter!("$1")), feed_bounds!())
    };
}

macro_rules! feed_sql {
    ($source:expr, $personal:literal) => {
        concat!(
            "WITH actor AS MATERIALIZED (
               SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
               WHERE s.token_hash=$1::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
                 AND u.account_state='active'
             ), chosen AS MATERIALIZED (
               SELECT f.book_id,f.chapter_id,f.released_at ",
            $source,
            $personal,
            "
              ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 25
             )
             SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms,
               r.chapter_id,c.chapter_no::text AS chapter_no,c.title AS chapter_title,
               to_char(r.released_at AT TIME ZONE 'UTC','DD.MM.YYYY HH24:MI') AS released_utc,
               (extract(epoch FROM r.released_at)*1000000)::bigint AS micros,
               auth.authenticated,
               EXISTS(SELECT 1 FROM reader_book_positions p JOIN actor a ON a.id=p.user_id
                      WHERE p.book_id=r.book_id) AS reading,
               EXISTS(SELECT 1 FROM reader_library_items l JOIN actor a ON a.id=l.user_id
                      WHERE l.book_id=r.book_id) AS saved
             FROM (SELECT EXISTS(SELECT 1 FROM actor) AS authenticated) auth
             LEFT JOIN chosen r ON true
             LEFT JOIN books b ON b.id=r.book_id
             LEFT JOIN chapters c ON c.id=r.chapter_id AND c.book_id=r.book_id
             ORDER BY r.released_at DESC,r.book_id DESC,r.chapter_id DESC"
        )
    };
}

const ALL_FEED_SQL: &str = feed_sql!(all_release_source!(), "");
const PERSONAL_FEED_SQL: &str = feed_sql!(
    personal_release_source!(),
    "AND ($5::text='all'
        OR ($5='saved' AND EXISTS (
          SELECT 1 FROM reader_library_items l JOIN actor a ON a.id=l.user_id
          WHERE l.book_id=f.book_id))
        OR ($5='reading' AND EXISTS (
          SELECT 1 FROM reader_book_positions p JOIN actor a ON a.id=p.user_id
          WHERE p.book_id=f.book_id)))
"
);

impl PgShowcases {
    /// Each page contains at most 24 release facts; group those facts in the
    /// presentation layer. The same book can have older releases on later
    /// pages, but a release fact cannot repeat under an unchanged source.
    pub async fn release_feed(
        &self,
        filter: ReleaseFeedFilter,
        before: Option<ReleaseFeedCursor>,
    ) -> Result<ReleaseFeedPage, SearchError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='300ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let sql = match filter {
            ReleaseFeedFilter::All => ALL_FEED_SQL,
            ReleaseFeedFilter::Saved | ReleaseFeedFilter::Reading => PERSONAL_FEED_SQL,
        };
        let query = sqlx::query(sql)
            .bind(self.session_digest.as_ref().map(|digest| digest.as_slice()))
            .bind(before.map(|cursor| cursor.micros))
            .bind(before.map_or(i64::MAX, |cursor| cursor.book_id))
            .bind(before.map_or(i64::MAX, |cursor| cursor.chapter_id));
        let query = match filter {
            ReleaseFeedFilter::All => query,
            ReleaseFeedFilter::Saved | ReleaseFeedFilter::Reading => query.bind(filter.key()),
        };
        let rows = query
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        if rows.len() > PAGE_FACTS + 1 {
            return Err(SearchError::Unavailable);
        }
        let authenticated = rows
            .first()
            .ok_or(SearchError::Unavailable)?
            .try_get("authenticated")
            .map_err(|_| SearchError::Unavailable)?;
        let mut facts = Vec::new();
        let mut last = None;
        let mut has_more = false;
        for row in rows {
            let chapter_id: Option<i64> = row
                .try_get("chapter_id")
                .map_err(|_| SearchError::Unavailable)?;
            let Some(chapter_id) = chapter_id else {
                continue;
            };
            if facts.len() == PAGE_FACTS {
                has_more = true;
                break;
            }
            let book_id = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
            let micros = row
                .try_get("micros")
                .map_err(|_| SearchError::Unavailable)?;
            last = Some(
                ReleaseFeedCursor::new(micros, book_id, chapter_id)
                    .ok_or(SearchError::Unavailable)?,
            );
            let chapter = ReleaseDetails {
                chapter_id: u64::try_from(chapter_id).map_err(|_| SearchError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| SearchError::Unavailable)?,
                chapter_title: row
                    .try_get("chapter_title")
                    .map_err(|_| SearchError::Unavailable)?,
                released_utc: row
                    .try_get("released_utc")
                    .map_err(|_| SearchError::Unavailable)?,
            };
            let reading = row
                .try_get("reading")
                .map_err(|_| SearchError::Unavailable)?;
            let saved = row.try_get("saved").map_err(|_| SearchError::Unavailable)?;
            facts.push(ReleaseFeedFact {
                book: decode_book(row)?,
                chapter,
                released_at_micros: micros,
                reading,
                saved,
            });
        }
        Ok(ReleaseFeedPage {
            facts,
            next: if has_more { last } else { None },
            authenticated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_query_omits_personal_filter_but_keeps_live_guards() {
        assert!(!ALL_FEED_SQL.contains("$5"));
        assert!(PERSONAL_FEED_SQL.contains("$5"));
        for sql in [ALL_FEED_SQL, PERSONAL_FEED_SQL] {
            for guard in [
                "rec_book_preferences",
                "rec_topic_preferences",
                "chapter_publications",
                "s.revoked_at IS NULL",
                "f.released_at,f.book_id,f.chapter_id",
                "LIMIT 25",
            ] {
                assert!(sql.contains(guard), "missing {guard}");
            }
        }
    }

    #[test]
    fn cursor_is_bounded_and_round_trips_microseconds() {
        let cursor = ReleaseFeedCursor::parse("1797955200123456.7.42").unwrap();
        assert_eq!(cursor.token(), "1797955200123456.7.42");
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "-1.2.3",
            "1.0.3",
            "1.2.0",
            "9000000000000001.2.3",
        ] {
            assert!(ReleaseFeedCursor::parse(bad).is_none());
        }
    }
}
