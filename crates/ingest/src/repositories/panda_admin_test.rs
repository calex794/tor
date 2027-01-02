//! F60: live session and exact operator-configured test recipient.
//! SQL context locks remain held through the settings or enqueue transaction.
use crate::domain::{
    panda_admin_test::{Action, Mode, Revisions, Target, View},
    panda_inbox::InboxError,
};
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone)]
pub struct PgPandaAdminTest {
    pool: PgPool,
}

fn unavailable(_: sqlx::Error) -> InboxError {
    InboxError::Unavailable
}

impl PgPandaAdminTest {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn locked_view(
        tx: &mut Transaction<'_, Postgres>,
        digest: &[u8; 32],
        target: Target,
    ) -> Result<Option<View>, InboxError> {
        let binding: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM public.panda_admin_test_web_actor($1) a
             JOIN public.panda_identity_bindings b ON b.user_id=a.actor
             JOIN public.panda_bot_contacts c ON c.binding_id=b.id
             WHERE b.stage='test' AND b.revoked_at IS NULL
               AND c.bot_id=$2 AND c.stage='test'
               AND c.chat_id=$3 AND c.telegram_user_id=$3",
        )
        .bind(digest.as_slice())
        .bind(target.bot())
        .bind(target.chat())
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        let Some(binding) = binding else {
            return Ok(None);
        };
        let row: Option<(i64, bool, bool, i64, String, i64)> = sqlx::query_as(
            "SELECT actor,contact_ready,paused,channel_revision,mode,category_revision
             FROM public.panda_admin_test_notification_context($1,$2,$3)",
        )
        .bind(digest.as_slice())
        .bind(target.bot())
        .bind(binding)
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        let Some((actor, ready, paused, channel, mode, category)) = row else {
            return Ok(None);
        };
        let approved: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM public.panda_bot_contacts
             WHERE binding_id=$1 AND bot_id=$2 AND stage='test'
               AND chat_id=$3 AND telegram_user_id=$3)",
        )
        .bind(binding)
        .bind(target.bot())
        .bind(target.chat())
        .fetch_one(&mut **tx)
        .await
        .map_err(unavailable)?;
        if !approved {
            return Ok(None);
        }
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT CASE
                WHEN status IN ('pending','deferred','leased') AND expires_at<=clock_timestamp()
                    THEN 'expired'
                WHEN status='handoff' AND lease_until<=clock_timestamp()
                    THEN 'awaiting_reconciliation'
                ELSE status END
             FROM public.panda_delivery_intents
             WHERE bot_id=$1 AND recipient_user_id=$2 AND binding_revision=$3
               AND purpose='admin_test' ORDER BY id DESC LIMIT 1",
        )
        .bind(target.bot())
        .bind(actor)
        .bind(binding)
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        let request: String = sqlx::query_scalar("SELECT gen_random_uuid()::text")
            .fetch_one(&mut **tx)
            .await
            .map_err(unavailable)?;
        Ok(Some(View {
            revisions: Revisions {
                binding,
                channel,
                category,
            },
            ready,
            paused,
            mode: Mode::parse(&mode)?,
            latest,
            request,
        }))
    }

    pub async fn view(
        &self,
        digest: &[u8; 32],
        target: Target,
    ) -> Result<Option<View>, InboxError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let view = Self::locked_view(&mut tx, digest, target).await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(view)
    }

    pub async fn change(
        &self,
        digest: &[u8; 32],
        target: Target,
        expected: Revisions,
        action: Action<'_>,
    ) -> Result<(), InboxError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let view = Self::locked_view(&mut tx, digest, target).await?;
        let Some(view) = view else {
            tx.rollback().await.map_err(unavailable)?;
            return Err(InboxError::Conflict);
        };
        if view.revisions != expected {
            tx.rollback().await.map_err(unavailable)?;
            return Err(InboxError::Conflict);
        }
        if let Action::Enqueue(request) = action {
            let intent: Option<i64> = sqlx::query_scalar(
                "SELECT public.panda_admin_test_enqueue($1,$2,$3,$4,$5,$6::text::uuid)",
            )
            .bind(digest.as_slice())
            .bind(target.bot())
            .bind(expected.binding)
            .bind(expected.channel)
            .bind(expected.category)
            .bind(request)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
            if intent.is_none() {
                return Err(InboxError::Conflict);
            }
        } else {
            let (paused, mode) = match action {
                Action::Enable => (false, Mode::Immediate),
                Action::Pause if view.mode != Mode::Digest => (true, view.mode),
                Action::Revoke => (true, Mode::Off),
                _ => return Err(InboxError::Invalid),
            };
            let saved: bool = sqlx::query_scalar(
                "SELECT public.panda_admin_test_set_consent($1,$2,$3,$4,$5,$6,$7)",
            )
            .bind(digest.as_slice())
            .bind(target.bot())
            .bind(expected.binding)
            .bind(expected.channel)
            .bind(expected.category)
            .bind(paused)
            .bind(mode.value())
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
            if !saved {
                return Err(InboxError::Conflict);
            }
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }
}

impl PgPandaAdminTest {
    pub(crate) async fn issue_link(
        &self,
        digest: &[u8; 32],
        target: Target,
        challenge: &[u8; 32],
    ) -> Result<String, InboxError> {
        let id: Option<String> =
            sqlx::query_scalar("SELECT public.panda_admin_test_issue_link($1,$2,$3)::text")
                .bind(target.bot())
                .bind(challenge.as_slice())
                .bind(digest.as_slice())
                .fetch_one(&self.pool)
                .await
                .map_err(unavailable)?;
        id.ok_or(InboxError::Conflict)
    }

    pub(crate) async fn review_link(
        &self,
        digest: &[u8; 32],
        target: Target,
        id: &str,
    ) -> Result<i64, InboxError> {
        let actor: Option<i64> = sqlx::query_scalar(
            "SELECT r.actor FROM public.panda_admin_test_link_review($1::text::uuid,$2,$3) r
             JOIN public.panda_link_challenges c ON c.id=$1::text::uuid
             WHERE r.telegram_user_id=$4 AND c.telegram_user_id=$4
               AND c.admin_test_attached_update_id IS NOT NULL
               AND c.admin_test_confirmed_update_id>c.admin_test_attached_update_id",
        )
        .bind(id)
        .bind(target.bot())
        .bind(digest.as_slice())
        .bind(target.chat())
        .fetch_optional(&self.pool)
        .await
        .map_err(unavailable)?;
        actor.ok_or(InboxError::Conflict)
    }
}
