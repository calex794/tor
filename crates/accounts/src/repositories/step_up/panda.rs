//! A-owned F56 adapter. Reuse the normal verified-password proof issuer;
//! no separate password verifier, public route, role or login grant.
use super::{StepUpBinding, StepUpIssueError};
use crate::{
    repositories::PgAccounts,
    services::security::{session_token_digest, VerifiedPassword},
};

const SCOPE: &str = "panda.admin.link.test.v1";

fn valid_challenge(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn valid_pair(bot: i64, telegram: i64, challenge: &str) -> bool {
    bot > 0 && (1..=9_007_199_254_740_991).contains(&telegram) && valid_challenge(challenge)
}

impl PgAccounts {
    /// Issue only after the user reviews the exact Telegram candidate and
    /// provides a fresh password via the existing bounded password worker.
    pub async fn issue_panda_admin_test_link_step_up(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        verified_password: &VerifiedPassword,
        bot: i64,
        challenge: &str,
        expected_telegram: i64,
    ) -> Result<String, StepUpIssueError> {
        if actor <= 0 || !valid_pair(bot, expected_telegram, challenge) {
            return Err(StepUpIssueError::InvalidIntent);
        }
        let review: Option<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT actor,telegram_user_id,intent_digest
             FROM public.panda_admin_test_link_review($1::text::uuid,$2,$3)",
        )
        .bind(challenge)
        .bind(bot)
        .bind(session_digest.as_slice())
        .fetch_optional(self.pool())
        .await
        .map_err(|_| StepUpIssueError::Unavailable)?;
        let (owner, telegram, digest) = review.ok_or(StepUpIssueError::StepUpRequired)?;
        if owner != actor || telegram != expected_telegram {
            return Err(StepUpIssueError::Forbidden);
        }
        let digest: [u8; 32] = digest
            .try_into()
            .map_err(|_| StepUpIssueError::Unavailable)?;
        self.issue_administrator_step_up(
            SCOPE,
            actor,
            session_digest,
            verified_password,
            StepUpBinding {
                request_id: bot,
                revision: telegram,
                digest: &digest,
            },
        )
        .await
    }

    /// The future web adapter must also enforce CSRF/Origin. This method
    /// does not accept a posted actor, arbitrary scope or arbitrary digest.
    pub async fn confirm_panda_admin_test_link(
        &self,
        session_digest: &[u8; 32],
        proof: &str,
        bot: i64,
        challenge: &str,
        expected_telegram: i64,
    ) -> Result<Option<i64>, StepUpIssueError> {
        if !valid_pair(bot, expected_telegram, challenge)
            || proof.len() != 43
            || !proof
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(StepUpIssueError::InvalidIntent);
        }
        let proof_digest = session_token_digest(proof);
        sqlx::query_scalar("SELECT public.panda_admin_test_confirm_web($1::text::uuid,$2,$3,$4,$5)")
            .bind(challenge)
            .bind(bot)
            .bind(session_digest.as_slice())
            .bind(proof_digest.as_slice())
            .bind(expected_telegram)
            .fetch_one(self.pool())
            .await
            .map_err(|_| StepUpIssueError::Unavailable)
    }
}
