//! Server-only access to the existing inbox. No additional queue or lease.
use super::{database_error, PgPandaInbox};
use crate::domain::{
    panda_community::{check_scope, Action, Consumption, MAX_PENDING_PAGE},
    panda_inbox::{InboxError, Scope},
};

impl PgPandaInbox {
    pub(crate) async fn pending_promo_ids(
        &self,
        scope: Scope,
        after: i64,
        limit: i64,
    ) -> Result<Vec<i64>, InboxError> {
        check_scope(scope)?;
        if after < -1 || !(1..=MAX_PENDING_PAGE).contains(&limit) {
            return Err(InboxError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT i.update_id FROM public.panda_inbox i
             JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
             JOIN public.panda_service_principals p ON p.bot_id=s.bot_id
             WHERE s.bot_id=$1 AND s.stage=$2 AND s.profile='promo'
               AND s.enabled AND p.enabled AND i.update_id>$3
             ORDER BY i.update_id LIMIT $4",
        )
        .bind(scope.bot_id)
        .bind(scope.stage)
        .bind(after)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn promo_envelope(
        &self,
        scope: Scope,
        id: i64,
    ) -> Result<Option<Vec<u8>>, InboxError> {
        check_scope(scope)?;
        if id < 0 {
            return Err(InboxError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT i.envelope FROM public.panda_inbox i
             JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
             JOIN public.panda_service_principals p ON p.bot_id=s.bot_id
             WHERE s.bot_id=$1 AND s.stage=$2 AND s.profile='promo'
               AND s.enabled AND p.enabled AND i.update_id=$3",
        )
        .bind(scope.bot_id)
        .bind(scope.stage)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn finish_promo(
        &self,
        scope: Scope,
        id: i64,
        envelope: &[u8],
        action: Action,
    ) -> Result<Consumption, InboxError> {
        check_scope(scope)?;
        let (kind, chat) = match action {
            Action::Diagnostic => ("diagnostic", None),
            Action::InvalidateMembership(chat) => ("membership", Some(chat)),
        };
        let result: Option<String> =
            sqlx::query_scalar("SELECT public.panda_finish_promo_event($1,$2,$3,$4,$5,$6)")
                .bind(scope.bot_id)
                .bind(scope.stage)
                .bind(id)
                .bind(envelope)
                .bind(kind)
                .bind(chat)
                .fetch_one(&self.pool)
                .await
                .map_err(database_error)?;
        match result.as_deref() {
            Some("diagnostic") => Ok(Consumption::Diagnostic),
            Some("invalidated") => Ok(Consumption::Invalidated),
            Some("ignored") => Ok(Consumption::Ignored),
            None => Ok(Consumption::Missing),
            _ => Err(InboxError::Unavailable),
        }
    }
}
