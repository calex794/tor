//! TEAM-08: directory from the canonical public book and roster projections.
use super::{unavailable, PgTeamPublication, TeamError};

pub const TEAM_DIRECTORY_PAGE_SIZE: i64 = 16;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TeamDirectorySort {
    #[default]
    Daily,
    Books,
    Likes,
    Members,
    Recent,
    Name,
}

impl TeamDirectorySort {
    pub fn key(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Books => "books",
            Self::Likes => "likes",
            Self::Members => "members",
            Self::Recent => "recent",
            Self::Name => "name",
        }
    }

    pub fn parse(value: &str) -> Result<Self, TeamError> {
        match value {
            "daily" => Ok(Self::Daily),
            "books" => Ok(Self::Books),
            "likes" => Ok(Self::Likes),
            "members" => Ok(Self::Members),
            "recent" => Ok(Self::Recent),
            "name" => Ok(Self::Name),
            _ => Err(TeamError::Invalid),
        }
    }
}

#[derive(Clone, Copy)]
pub struct TeamDirectoryQuery<'a> {
    pub search: &'a str,
    pub sort: TeamDirectorySort,
    pub page: i64,
}

impl TeamDirectoryQuery<'_> {
    fn offset(self) -> Result<i64, TeamError> {
        if self.search.chars().count() > 200 || self.search.chars().any(char::is_control) {
            return Err(TeamError::Invalid);
        }
        self.page
            .checked_sub(1)
            .filter(|value| *value >= 0)
            .and_then(|value| value.checked_mul(TEAM_DIRECTORY_PAGE_SIZE))
            .ok_or(TeamError::Invalid)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TeamDirectoryEntry {
    pub id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub public_books: i64,
    pub public_likes: i64,
    pub public_members: i64,
    pub has_cover: bool,
    pub can_apply: bool,
    pub pending_application: bool,
    pub previews: Vec<(i64, String)>,
}

#[derive(sqlx::FromRow)]
struct DirectoryRow {
    id: i64,
    slug: String,
    name: String,
    description: String,
    public_books: i64,
    public_likes: i64,
    public_members: i64,
    has_cover: bool,
    can_apply: bool,
    pending_application: bool,
    preview_ids: Vec<i64>,
    preview_titles: Vec<String>,
}

impl PgTeamPublication {
    /// Search, visibility and ordering precede pagination. The server date
    /// seeds only the ordering, never a user's identity. Relative order is
    /// identical for eligible teams/books during a Moscow calendar day.
    /// No row-per-card requests, random(), or private membership data.
    pub async fn public_directory(
        &self,
        digest: Option<&[u8; 32]>,
        query: TeamDirectoryQuery<'_>,
    ) -> Result<Vec<TeamDirectoryEntry>, TeamError> {
        let offset = query.offset()?;
        let mut tx = self.bounded_transaction().await?;
        let rows = sqlx::query_as::<_, DirectoryRow>(
            "WITH viewer AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.account_state='active' AND s.token_hash=$1::bytea
                   AND s.revoked_at IS NULL AND s.expires_at>now()
             ), day_seed AS (
                 SELECT to_char(now() AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD') AS day
             ), candidates AS MATERIALIZED (
                 SELECT t.id,s.slug,t.name,left(t.description,240) AS description,t.created_at,
                        t.owner_user_id,t.accepts_applications
                 FROM translation_teams t
                 JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                 JOIN translation_team_slugs s ON s.team_id=t.id AND s.is_current
                 WHERE t.public_profile_enabled AND ($2='' OR strpos(lower(t.name),lower($2))>0)
             ), eligible AS MATERIALIZED (
                 SELECT b.team_id,b.book_id,b.title FROM translation_team_public_books b
                 JOIN candidates t ON t.id=b.team_id LEFT JOIN viewer v ON TRUE
                 WHERE b.access_level='basic' OR (b.access_level='adult' AND v.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants g WHERE g.user_id=v.id
                          AND g.level='pro_adult' AND g.is_active))
             ), scored AS MATERIALIZED (
                 SELECT e.team_id,e.book_id,count(l.book_id) AS likes FROM eligible e
                 LEFT JOIN book_likes l ON l.book_id=e.book_id
                 GROUP BY e.team_id,e.book_id
             ), stats AS (
                 SELECT team_id,count(*) AS public_books,COALESCE(sum(likes),0)::bigint AS public_likes
                 FROM scored GROUP BY team_id
             ), ordered AS MATERIALIZED (
                 SELECT c.*,stats.public_books,stats.public_likes,
                    (SELECT count(*) FROM translation_team_public_members m
                     WHERE m.team_id=c.id) AS public_members,
                    md5('team-directory:' || day_seed.day || ':' || c.id::text) AS daily_key
                 FROM candidates c JOIN stats ON stats.team_id=c.id CROSS JOIN day_seed
             ), page AS MATERIALIZED (
                 SELECT *,row_number() OVER (
                     ORDER BY CASE WHEN $3='daily' THEN daily_key END,
                              CASE WHEN $3='books' THEN public_books END DESC,
                              CASE WHEN $3='likes' THEN public_likes END DESC,
                              CASE WHEN $3='members' THEN public_members END DESC,
                              CASE WHEN $3='recent' THEN created_at END DESC,
                              CASE WHEN $3='name' THEN lower(name) END,
                              id DESC
                 ) AS position
                 FROM ordered ORDER BY position LIMIT $4 OFFSET $5
             )
             SELECT p.id,p.slug,p.name,p.description,p.public_books,p.public_likes,p.public_members,
                    EXISTS(SELECT 1 FROM translation_team_media_candidates c
                           WHERE c.team_id=p.id AND c.kind='cover' AND c.status='approved') AS has_cover,
                    (p.accepts_applications AND p.owner_user_id IS DISTINCT FROM v.id
                     AND NOT EXISTS(SELECT 1 FROM translation_team_members m
                         WHERE m.team_id=p.id AND m.user_id=v.id)
                     AND pending.id IS NULL) AS can_apply,
                    (pending.id IS NOT NULL) AS pending_application,
                    previews.ids AS preview_ids,previews.titles AS preview_titles
             FROM page p CROSS JOIN day_seed LEFT JOIN viewer v ON TRUE
             LEFT JOIN translation_team_applications pending
               ON pending.team_id=p.id AND pending.applicant_user_id=v.id AND pending.status='pending'
             CROSS JOIN LATERAL (
                 SELECT array_agg(b.book_id ORDER BY b.preview_key,b.book_id) AS ids,
                        array_agg(b.title ORDER BY b.preview_key,b.book_id) AS titles
                 FROM (
                     SELECT e.book_id,e.title,
                            md5('team-preview:' || day_seed.day || ':' || e.book_id::text) AS preview_key
                     FROM eligible e WHERE e.team_id=p.id
                     ORDER BY preview_key,e.book_id LIMIT 6
                 ) b
             ) previews
             ORDER BY p.position",
        )
        .bind(digest.map(|value| value.as_slice()))
        .bind(query.search.trim())
        .bind(query.sort.key())
        .bind(TEAM_DIRECTORY_PAGE_SIZE + 1)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|r| TeamDirectoryEntry {
                id: r.id,
                slug: r.slug,
                name: r.name,
                description: r.description,
                public_books: r.public_books,
                public_likes: r.public_likes,
                public_members: r.public_members,
                has_cover: r.has_cover,
                can_apply: r.can_apply,
                pending_application: r.pending_application,
                previews: r.preview_ids.into_iter().zip(r.preview_titles).collect(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_query_and_closed_sort() {
        let query = TeamDirectoryQuery {
            search: "Книги",
            sort: TeamDirectorySort::Daily,
            page: 2,
        };
        assert_eq!(query.offset(), Ok(16));
        for page in [0, -1, i64::MAX] {
            assert_eq!(
                TeamDirectoryQuery { page, ..query }.offset(),
                Err(TeamError::Invalid)
            );
        }
        assert_eq!(
            TeamDirectoryQuery {
                search: "bad\nquery",
                ..query
            }
            .offset(),
            Err(TeamError::Invalid)
        );
        assert_eq!(
            TeamDirectorySort::parse("random()"),
            Err(TeamError::Invalid)
        );
    }
}
