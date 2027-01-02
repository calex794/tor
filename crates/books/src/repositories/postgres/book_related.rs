//! S020: directed promotional related-book links; one SQL edge per direction.
//! A source is controlled by an active Book member. Search and display expose only live
//! public target books, never private names or hidden administration holds.
use super::{PgAuthoring, PgCatalog};
use crate::services::{authoring::AuthorError, book_registration::normalized_title};
use sqlx::{Postgres, Row, Transaction};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedBookCard {
    pub id: i64,
    pub title: String,
}

#[derive(Debug)]
pub struct ManagedRelatedBooks {
    pub title: String,
    pub linked: Vec<RelatedBookCard>,
}

/// Read the actor's active Book membership only after the source Book row is
/// locked. This closes the TOCTOU window with an owner's collaborator revoke:
/// both operations lock Book first, then BookMember. FOR SHARE also serializes
/// direct membership changes against this transaction.
pub(super) async fn lock_manageable_member(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book_id: i64,
) -> Result<(), AuthorError> {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT m.role FROM book_members m
         JOIN books b ON b.id=m.book_id
         WHERE m.book_id=$1 AND m.user_id=$2 AND m.is_active
           AND (m.role IN ('translator','moderator')
                OR (m.role='owner' AND b.owner_user_id=$2))
         FOR SHARE OF m",
    )
    .bind(book_id)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    role.ok_or(AuthorError::Missing)?;
    Ok(())
}

/// New-book selection uses the same public/basic gate as title suggestions.
/// Lock selected targets before inserting the draft; a hold or withdrawal
/// cannot race the creation command.
pub(super) async fn lock_creation_targets(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[i64],
) -> Result<(), AuthorError> {
    if ids.is_empty() {
        return Ok(());
    }
    let found: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM books
         WHERE id=ANY($1::bigint[])
           AND visibility='public' AND visibility_status='active'
           AND access_level='basic'
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
           AND NOT admin_hold AND NOT is_deleted
         ORDER BY id FOR UPDATE",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if found.as_slice() != ids {
        return Err(AuthorError::Missing);
    }
    Ok(())
}

pub(super) async fn insert_link(
    tx: &mut Transaction<'_, Postgres>,
    book_id: i64,
    target_id: i64,
) -> Result<(), AuthorError> {
    sqlx::query(
        "INSERT INTO book_related_directed_links(source_book_id,target_book_id)
         VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(book_id)
    .bind(target_id)
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(())
}

fn related_target_id(raw: &str) -> Option<i64> {
    let value = raw.trim();
    let value = value
        .strip_prefix("https://pandaolate.ru/books/")
        .or_else(|| value.strip_prefix("/books/"))
        .unwrap_or(value);
    value.parse::<i64>().ok().filter(|id| *id > 0)
}

impl PgAuthoring {
    pub async fn manageable_related_books(
        &self,
        actor: i64,
        book_id: i64,
    ) -> Result<Option<ManagedRelatedBooks>, AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let title: Option<String> = sqlx::query_scalar(
            "SELECT b.title FROM books b WHERE b.id=$1
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND b.lifecycle_status<>'ordinary_deleted'
               AND EXISTS (
                 SELECT 1 FROM book_members m
                 WHERE m.book_id=b.id AND m.user_id=$2 AND m.is_active
                   AND (m.role IN ('translator','moderator')
                        OR (m.role='owner' AND b.owner_user_id=$2))
               )",
        )
        .bind(book_id)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some(title) = title else {
            return Ok(None);
        };
        let rows = sqlx::query(
            "SELECT target.id, target.title
             FROM book_related_directed_links AS link
             JOIN books AS target ON target.id=link.target_book_id
             WHERE link.source_book_id=$1
               AND target.visibility='public' AND target.visibility_status='active'
               AND target.lifecycle_status<>'ordinary_deleted'
               AND NOT target.admin_hold AND NOT target.is_deleted
             ORDER BY target.id LIMIT 100",
        )
        .bind(book_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let linked = rows
            .into_iter()
            .map(|row| {
                Ok(RelatedBookCard {
                    id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect::<Result<Vec<_>, AuthorError>>()?;
        Ok(Some(ManagedRelatedBooks { title, linked }))
    }

    /// Exact main-title, numeric ID or canonical book-link match.
    pub async fn find_related_candidates(
        &self,
        actor: i64,
        book_id: i64,
        title: &str,
    ) -> Result<Vec<RelatedBookCard>, AuthorError> {
        self.find_related_candidates_scoped(actor, book_id, title, "all")
            .await
    }

    /// The scope narrows the existing public candidate gate; it never grants
    /// access to private books, hidden team links or other owners' settings.
    pub async fn find_related_candidates_scoped(
        &self,
        actor: i64,
        book_id: i64,
        title: &str,
        scope: &str,
    ) -> Result<Vec<RelatedBookCard>, AuthorError> {
        if !matches!(scope, "all" | "mine" | "team") {
            return Err(AuthorError::Invalid);
        }
        if self
            .manageable_related_books(actor, book_id)
            .await?
            .is_none()
        {
            return Err(AuthorError::Missing);
        }
        let needle = normalized_title(title);
        if needle.is_empty() || needle.chars().count() > 200 {
            return Err(AuthorError::Invalid);
        }
        let target_id = related_target_id(title);
        let rows = sqlx::query(
            "SELECT target.id, target.title FROM books target
             WHERE target.id<>$1
               AND target.visibility='public' AND target.visibility_status='active'
               AND target.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT target.admin_hold AND NOT target.is_deleted
               AND (book_registration_legacy_title_key(target.title)=$2 OR target.id=$3)
               AND (
                 $4='all'
                 OR ($4='mine' AND target.owner_user_id=$5 AND EXISTS (
                     SELECT 1 FROM book_members m
                     WHERE m.book_id=target.id AND m.user_id=$5
                       AND m.role='owner' AND m.is_active
                 ))
                 OR ($4='team' AND EXISTS (
                     SELECT 1 FROM books source
                     JOIN translation_team_books origin ON origin.book_id=source.id
                       AND origin.is_active AND NOT origin.team_hidden
                     JOIN translation_team_books link ON link.team_id=origin.team_id
                       AND link.book_id=target.id AND link.is_active AND NOT link.team_hidden
                     JOIN translation_teams t ON t.id=origin.team_id
                     JOIN users tu ON tu.id=t.owner_user_id AND tu.account_state='active'
                     JOIN users u ON u.id=target.owner_user_id AND u.account_state='active'
                     WHERE source.id=$1
                       AND (source.owner_user_id=t.owner_user_id OR EXISTS (
                         SELECT 1 FROM translation_team_members m
                         WHERE m.team_id=t.id AND m.user_id=source.owner_user_id
                       ))
                       AND (target.owner_user_id=t.owner_user_id OR EXISTS (
                         SELECT 1 FROM translation_team_members m
                         WHERE m.team_id=t.id AND m.user_id=target.owner_user_id
                       ))
                       AND EXISTS (
                         SELECT 1 FROM book_members m
                         WHERE m.book_id=target.id AND m.user_id=target.owner_user_id
                           AND m.role='owner' AND m.is_active
                       )
                 ))
               )
             ORDER BY target.id LIMIT 20",
        )
        .bind(book_id)
        .bind(needle)
        .bind(target_id)
        .bind(scope)
        .bind(actor)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                Ok(RelatedBookCard {
                    id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect()
    }

    pub async fn add_related_book(
        &self,
        actor: i64,
        book_id: i64,
        target_id: i64,
    ) -> Result<(), AuthorError> {
        if actor <= 0 || book_id <= 0 || target_id <= 0 || book_id == target_id {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Deterministic row lock order avoids A->B / B->A link deadlocks.
        // A concurrent visibility/hold change must not race this insertion.
        let rows = sqlx::query(
            "SELECT id, visibility, visibility_status, lifecycle_status, admin_hold, is_deleted
             FROM books WHERE id=ANY($1::bigint[])
             ORDER BY id FOR UPDATE",
        )
        .bind(vec![book_id, target_id])
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if rows.len() != 2 {
            return Err(AuthorError::Missing);
        }
        let mut source_ok = false;
        let mut target_ok = false;
        for row in rows {
            let id: i64 = row.try_get("id").map_err(|_| AuthorError::Unavailable)?;
            let held: bool = row
                .try_get("admin_hold")
                .map_err(|_| AuthorError::Unavailable)?;
            let deleted: bool = row
                .try_get("is_deleted")
                .map_err(|_| AuthorError::Unavailable)?;
            let lifecycle: String = row
                .try_get("lifecycle_status")
                .map_err(|_| AuthorError::Unavailable)?;
            if id == book_id {
                // Pending deletion retains member management, but a completed
                // ordinary deletion is a read-only tombstone for past buyers.
                source_ok = lifecycle != "ordinary_deleted" && !held && !deleted;
            } else if id == target_id {
                let visibility: String = row
                    .try_get("visibility")
                    .map_err(|_| AuthorError::Unavailable)?;
                let moderation: String = row
                    .try_get("visibility_status")
                    .map_err(|_| AuthorError::Unavailable)?;
                target_ok = visibility == "public"
                    && moderation == "active"
                    && !matches!(lifecycle.as_str(), "pending_deletion" | "ordinary_deleted")
                    && !held
                    && !deleted;
            }
        }
        // Uniform 404 avoids probing unpublished targets or private owners.
        if !source_ok || !target_ok {
            return Err(AuthorError::Missing);
        }
        lock_manageable_member(&mut tx, actor, book_id).await?;
        insert_link(&mut tx, book_id, target_id).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }

    pub async fn remove_related_book(
        &self,
        actor: i64,
        book_id: i64,
        target_id: i64,
    ) -> Result<bool, AuthorError> {
        if actor <= 0 || book_id <= 0 || target_id <= 0 || book_id == target_id {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let allowed: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b WHERE b.id=$1
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status<>'ordinary_deleted'
             FOR UPDATE OF b",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if allowed.is_none() {
            return Err(AuthorError::Missing);
        }
        lock_manageable_member(&mut tx, actor, book_id).await?;
        let deleted = sqlx::query(
            "DELETE FROM book_related_directed_links
             WHERE source_book_id=$1 AND target_book_id=$2",
        )
        .bind(book_id)
        .bind(target_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected()
            > 0;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(deleted)
    }
}
/// Explicit NEwBOO related-book links, not automatically inferred recommendations.
/// Both the source and every target must still pass the live public-book gate.
/// One indexed query, bounded to 12 cards. Pending-deletion Books are unlisted
/// on both sides; the separate authorized management view is unchanged.
impl PgCatalog {
    pub async fn public_related_books(
        &self,
        book_id: i64,
    ) -> Result<Vec<RelatedBookCard>, AuthorError> {
        if book_id <= 0 {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT target.id, target.title
             FROM books AS source
             JOIN book_related_directed_links AS link
               ON source.id=link.source_book_id
             JOIN books AS target ON target.id=link.target_book_id
             WHERE source.id=$1
               AND source.visibility='public' AND source.visibility_status='active'
               AND source.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT source.admin_hold AND NOT source.is_deleted
               AND target.visibility='public' AND target.visibility_status='active' AND target.access_level='basic'
               AND target.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT target.admin_hold AND NOT target.is_deleted
             ORDER BY target.id LIMIT 12",
        )
        .bind(book_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                Ok(RelatedBookCard {
                    id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn related_target_accepts_only_positive_ids_and_canonical_links() {
        for input in ["42", " 42 ", "/books/42", "https://pandaolate.ru/books/42"] {
            assert_eq!(related_target_id(input), Some(42));
        }
        for input in [
            "0",
            "-1",
            "/books/42/chapters/7",
            "https://other.example/books/42",
        ] {
            assert_eq!(related_target_id(input), None);
        }
    }

    #[test]
    fn s020_self_link_does_not_create_an_edge() {
        assert_eq!(normalized_title(" Ёж — и   кот "), "еж и кот");
    }
}
