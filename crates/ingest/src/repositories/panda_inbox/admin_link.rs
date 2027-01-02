//! Read and finish only the exact persisted test Admin envelope.
use super::{database_error, PgPandaInbox};
use crate::domain::{
    panda_admin_link::{LinkConsumption, LinkEvent, MAX_PENDING_LINK_PAGE},
    panda_admin_test::Target,
    panda_inbox::InboxError,
};

impl PgPandaInbox {
    pub(crate) async fn pending_admin_link_ids(
        &self,
        target: Target,
        after: i64,
        limit: i64,
    ) -> Result<Vec<i64>, InboxError> {
        if after < -1 || !(1..=MAX_PENDING_LINK_PAGE).contains(&limit) {
            return Err(InboxError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT i.update_id FROM public.panda_inbox i
             JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
             JOIN public.panda_service_principals p ON p.bot_id=s.bot_id
             WHERE s.bot_id=$1 AND s.stage='test' AND s.profile='admin'
               AND s.enabled AND p.enabled AND i.update_id>$2
             ORDER BY i.update_id LIMIT $3",
        )
        .bind(target.bot())
        .bind(after)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn admin_link_envelope(
        &self,
        target: Target,
        id: i64,
    ) -> Result<Option<Vec<u8>>, InboxError> {
        if id < 0 {
            return Err(InboxError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT i.envelope FROM public.panda_inbox i
             JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
             JOIN public.panda_service_principals p ON p.bot_id=s.bot_id
             WHERE s.bot_id=$1 AND s.stage='test' AND s.profile='admin'
               AND s.enabled AND p.enabled AND i.update_id=$2",
        )
        .bind(target.bot())
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(database_error)
    }

    pub(crate) async fn finish_admin_link(
        &self,
        target: Target,
        id: i64,
        envelope: &[u8],
        event: LinkEvent,
    ) -> Result<LinkConsumption, InboxError> {
        let result: Option<String> = sqlx::query_scalar(
            "SELECT public.panda_finish_admin_test_link_event($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(target.bot())
        .bind(id)
        .bind(envelope)
        .bind(event.digest.as_slice())
        .bind(target.chat())
        .bind(event.date)
        .bind(event.kind.value())
        .fetch_one(&self.pool)
        .await
        .map_err(database_error)?;
        match result.as_deref() {
            Some("attached") => Ok(LinkConsumption::Attached),
            Some("confirmed") => Ok(LinkConsumption::Confirmed),
            Some("ignored") => Ok(LinkConsumption::Ignored),
            None => Ok(LinkConsumption::Missing),
            _ => Err(InboxError::Unavailable),
        }
    }
}
