//! TEAM-07C: recipient-scoped invitation inbox; no bearer secret leaves PG.
use super::{db_error, digest, PgTeamInvites, TeamError};

#[derive(Debug)]
pub struct InboxInvite {
    pub team_id: i64,
    pub team_name: String,
    pub reference: String,
}

fn parse_reference(reference: &str) -> Result<(i64, &str), TeamError> {
    let (team, hash) = reference
        .strip_prefix("inbox-")
        .and_then(|value| value.split_once('-'))
        .ok_or(TeamError::Missing)?;
    let team = team.parse::<i64>().map_err(|_| TeamError::Missing)?;
    if team <= 0
        || hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(TeamError::Missing);
    }
    Ok((team, hash))
}

impl PgTeamInvites {
    /// Only the exact active recipient and their live session may read offers.
    /// One pending offer per Team is guaranteed by the existing unique index.
    pub async fn incoming_invites(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<InboxInvite>, TeamError> {
        if before.is_some_and(|id| id <= 0) {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.application_transaction(actor, session_digest).await?;
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT i.team_id,t.name,encode(sha256(i.token_digest),'hex')
             FROM translation_team_invites i
             JOIN translation_teams t ON t.id=i.team_id
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE i.invitee_user_id=$1 AND i.inviter_user_id=t.owner_user_id
               AND i.status='pending' AND i.expires_at>now()
               AND ($2::bigint IS NULL OR i.team_id<$2)
               AND NOT EXISTS (SELECT 1 FROM translation_team_members m
                   WHERE m.team_id=i.team_id AND m.user_id=$1)
             ORDER BY i.team_id DESC LIMIT 50",
        )
        .bind(actor)
        .bind(before)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rows
            .into_iter()
            .map(|(team_id, team_name, hash)| InboxInvite {
                team_id,
                team_name,
                reference: format!("inbox-{team_id}-{hash}"),
            })
            .collect())
    }

    pub async fn invite_for_session(
        &self,
        owner: i64,
        session_digest: &[u8; 32],
        team: i64,
        email: &str,
        token: &str,
    ) -> Result<(), TeamError> {
        let tx = self.application_transaction(owner, session_digest).await?;
        self.invite_in_transaction(tx, owner, team, email, token)
            .await
    }

    /// The reference is a one-way hash of the stored digest, NOT the original
    /// token or its stored digest. It only selects an exact recipient-bound
    /// record; the shared decision transaction still locks/revalidates it.
    /// Legacy tokens use the same path for compatibility.
    pub async fn decide_for_session(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        reference: &str,
        accept: bool,
    ) -> Result<i64, TeamError> {
        let mut tx = self.application_transaction(actor, session_digest).await?;
        let hash: Vec<u8> = if reference.len() == 43 {
            // Every valid legacy token remains supported, even if its random
            // prefix happens to match the inbox reference namespace.
            digest(reference)?
        } else {
            let (team, hash) = parse_reference(reference)?;
            sqlx::query_scalar(
                "SELECT token_digest FROM translation_team_invites
                 WHERE team_id=$1 AND invitee_user_id=$2
                   AND sha256(token_digest)=decode($3,'hex')",
            )
            .bind(team)
            .bind(actor)
            .bind(hash)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?
            .ok_or(TeamError::Missing)?
        };
        self.decide_in_transaction(tx, actor, hash, accept).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_non_bearer_reference() {
        let hash = "a".repeat(64);
        let reference = format!("inbox-42-{hash}");
        assert_eq!(parse_reference(&reference), Ok((42, hash.as_str())));
        for invalid in [
            "inbox-0-a".to_owned(),
            format!("inbox-42-{}", "A".repeat(64)),
            format!("inbox-42-{hash}/"),
            "legacy".to_owned(),
        ] {
            assert_eq!(parse_reference(&invalid), Err(TeamError::Missing));
        }
    }
}
