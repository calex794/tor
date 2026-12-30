//! TEAM-03B: one read snapshot for the public Team header and paged Books.
use super::{unavailable, PgTeamPublication, TeamError};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TeamBookSort {
    #[default]
    Recent,
    Likes,
    Title,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TeamStorefrontQuery<'a> {
    pub search: &'a str,
    pub sort: TeamBookSort,
    pub offset: i64,
    pub limit: i64,
}

impl TeamStorefrontQuery<'_> {
    fn validate(self) -> Result<(), TeamError> {
        if self.search.chars().count() > 200
            || self.search.chars().any(char::is_control)
            || self.offset < 0
            || !(1..=100).contains(&self.limit)
        {
            return Err(TeamError::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicTeamBook {
    pub id: i64,
    pub title: String,
    pub likes: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TeamStorefront {
    pub team_id: i64,
    pub name: String,
    pub description: String,
    pub public_members: i64,
    pub public_books: i64,
    pub public_likes: i64,
    pub matching_books: i64,
    pub books: Vec<PublicTeamBook>,
}

#[derive(sqlx::FromRow)]
struct StorefrontRow {
    team_id: i64,
    name: String,
    description: String,
    public_members: i64,
    public_books: i64,
    public_likes: i64,
    matching_books: i64,
    book_id: Option<i64>,
    title: Option<String>,
    likes: Option<i64>,
}

impl PgTeamPublication {
    /// Public header totals and all pages use the same named-project
    /// projection. Age-ineligible Books cannot leak via totals or search.
    /// Search narrows the page and matching count, not the header totals.
    /// A closed Team is Missing, including with a valid member session.
    /// Private management is an independent, explicitly authorized path.
    pub async fn public_storefront(
        &self,
        team: i64,
        digest: Option<&[u8; 32]>,
        query: TeamStorefrontQuery<'_>,
    ) -> Result<TeamStorefront, TeamError> {
        if team <= 0 {
            return Err(TeamError::Invalid);
        }
        query.validate()?;
        let sort = match query.sort {
            TeamBookSort::Recent => "recent",
            TeamBookSort::Likes => "likes",
            TeamBookSort::Title => "title",
        };
        let mut tx = self.bounded_transaction().await?;
        let rows = sqlx::query_as::<_, StorefrontRow>(
            "WITH team AS MATERIALIZED (
                 SELECT t.id,t.name,t.description FROM translation_teams t
                 JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                 WHERE t.id=$1 AND t.public_profile_enabled
             ), viewer AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.account_state='active' AND s.token_hash=$2::bytea
                   AND s.revoked_at IS NULL AND s.expires_at>now()
             ), eligible AS MATERIALIZED (
                 SELECT b.book_id,b.title FROM translation_team_public_books b
                 JOIN team t ON t.id=b.team_id LEFT JOIN viewer v ON TRUE
                 WHERE b.access_level='basic' OR (b.access_level='adult' AND v.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                       SELECT 1 FROM user_level_grants g WHERE g.user_id=v.id
                         AND g.level='pro_adult' AND g.is_active))
             ), scored AS MATERIALIZED (
                 SELECT e.book_id,e.title,count(l.book_id) AS likes FROM eligible e
                 LEFT JOIN book_likes l ON l.book_id=e.book_id
                 GROUP BY e.book_id,e.title
             ), matched AS MATERIALIZED (
                 SELECT book_id,title,likes FROM scored
                 WHERE $3='' OR strpos(lower(title),lower($3))>0 OR book_id::text=$3
             ), totals AS (
                 SELECT count(*) AS public_books,COALESCE(sum(likes),0)::bigint AS public_likes
                 FROM scored
             ), page AS (
                 SELECT book_id,title,likes FROM matched
                 ORDER BY CASE WHEN $4='likes' THEN likes END DESC,
                          CASE WHEN $4='title' THEN lower(title) END ASC,
                          book_id DESC
                 LIMIT $5 OFFSET $6
             )
             SELECT t.id AS team_id,t.name,t.description,
                    (SELECT count(*) FROM translation_team_public_members m
                     WHERE m.team_id=t.id) AS public_members,
                    totals.public_books,totals.public_likes,
                    (SELECT count(*) FROM matched) AS matching_books,
                    p.book_id,p.title,p.likes
             FROM team t CROSS JOIN totals LEFT JOIN page p ON TRUE
             ORDER BY CASE WHEN $4='likes' THEN p.likes END DESC,
                      CASE WHEN $4='title' THEN lower(p.title) END ASC,p.book_id DESC",
        )
        .bind(team)
        .bind(digest.map(|value| value.as_slice()))
        .bind(query.search.trim())
        .bind(sort)
        .bind(query.limit)
        .bind(query.offset)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        let first = rows.first().ok_or(TeamError::Missing)?;
        let mut result = TeamStorefront {
            team_id: first.team_id,
            name: first.name.clone(),
            description: first.description.clone(),
            public_members: first.public_members,
            public_books: first.public_books,
            public_likes: first.public_likes,
            matching_books: first.matching_books,
            books: Vec::with_capacity(rows.len()),
        };
        for row in rows {
            match (row.book_id, row.title, row.likes) {
                (Some(id), Some(title), Some(likes)) => {
                    result.books.push(PublicTeamBook { id, title, likes });
                }
                (None, None, None) => {}
                _ => return Err(TeamError::Unavailable),
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_storefront_rejects_unbounded_or_invalid_query() {
        let good = TeamStorefrontQuery {
            search: "Книга",
            sort: TeamBookSort::Recent,
            offset: 0,
            limit: 24,
        };
        assert_eq!(good.validate(), Ok(()));
        for bad in [
            TeamStorefrontQuery { limit: 0, ..good },
            TeamStorefrontQuery { limit: 101, ..good },
            TeamStorefrontQuery { offset: -1, ..good },
            TeamStorefrontQuery {
                search: "bad\nquery",
                ..good
            },
        ] {
            assert_eq!(bad.validate(), Err(TeamError::Invalid));
        }
    }
}
