use super::postgres::unavailable;
use crate::domain::{Chat, MessagePage, Requester, SupportError};
use sqlx::{Postgres, Transaction};

async fn lock(tx: &mut Transaction<'_, Postgres>, key: &str) -> Result<(), SupportError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(key)
        .execute(&mut **tx)
        .await
        .map_err(unavailable)?;
    Ok(())
}

fn encoded(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(64);
    for byte in hash {
        write!(encoded, "{byte:02x}").expect("writing to String");
    }
    encoded
}

fn alias(hash: &[u8; 32]) -> String {
    format!("Гость {}", encoded(hash)[..6].to_uppercase())
}

pub(super) fn draft(who: &Requester) -> MessagePage {
    let (requester_id, guest_alias) = match who {
        Requester::Guest(hash) => (None, alias(hash)),
        Requester::User { id, .. } => (Some(*id), String::new()),
    };
    MessagePage {
        chat: Chat {
            id: 0,
            requester_id,
            guest_alias,
            last_message_id: None,
            last_message_preview: String::new(),
            unread: false,
            is_closed: false,
            status_revision: 0,
        },
        messages: Vec::new(),
        has_more: false,
    }
}

async fn user_chat(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    existing: Option<(i64, bool)>,
) -> Result<i64, SupportError> {
    if let Some((id, _)) = existing {
        return Ok(id);
    }
    sqlx::query_scalar(
        "INSERT INTO support_conversations(requester_user_id) VALUES($1)
         ON CONFLICT(requester_user_id) DO UPDATE SET requester_user_id=EXCLUDED.requester_user_id
         RETURNING id",
    )
    .bind(user)
    .fetch_one(&mut **tx)
    .await
    .map_err(unavailable)
}

pub(super) async fn ensure(
    tx: &mut Transaction<'_, Postgres>,
    who: &Requester,
) -> Result<i64, SupportError> {
    resolve(tx, who, true).await?.ok_or(SupportError::Denied)
}

/// A read may claim actual guest history for an authenticated owner, but
/// opening an empty composer or polling must never allocate a ticket.
pub(super) async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    who: &Requester,
    create: bool,
) -> Result<Option<i64>, SupportError> {
    let (user, guest) = match who {
        Requester::Guest(g) => (None, Some(g)),
        Requester::User { id, guest } => (Some(*id), guest.as_ref()),
    };
    // Every writer uses user -> guest -> conversation lock order.
    if let Some(user) = user {
        lock(tx, &format!("tor-support-user:{user}")).await?;
    }
    if let Some(hash) = guest {
        lock(tx, &format!("tor-support-guest:{}", encoded(hash))).await?;
        let consumed: Option<(i64, i64)> = sqlx::query_as(
            "SELECT user_id,conversation_id FROM support_guest_claims WHERE guest_identity_hash=$1",
        )
        .bind(hash.as_slice())
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        if let Some((owner, id)) = consumed {
            if user != Some(owner) {
                return Err(SupportError::Denied);
            }
            let has_history: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM support_messages m WHERE m.conversation_id=c.id)
                 FROM support_conversations c WHERE c.id=$1 AND c.requester_user_id=$2 FOR UPDATE",
            )
            .bind(id)
            .bind(owner)
            .fetch_optional(&mut **tx)
            .await
            .map_err(unavailable)?
            .ok_or(SupportError::Denied)?;
            return Ok((create || has_history).then_some(id));
        }
    }

    let existing_user: Option<(i64, bool)> = if let Some(user) = user {
        sqlx::query_as(
            "SELECT c.id, EXISTS(SELECT 1 FROM support_messages m WHERE m.conversation_id=c.id)
             FROM support_conversations c WHERE c.requester_user_id=$1 FOR UPDATE",
        )
        .bind(user)
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?
    } else {
        None
    };

    if let Some(hash) = guest {
        if create {
            sqlx::query(
                "DELETE FROM support_conversations WHERE guest_identity_hash=$1 AND expires_at<=now()",
            )
            .bind(hash.as_slice())
            .execute(&mut **tx)
            .await
            .map_err(unavailable)?;
        }
        let existing_guest: Option<(i64, bool)> = sqlx::query_as(
            "SELECT c.id, EXISTS(SELECT 1 FROM support_messages m WHERE m.conversation_id=c.id)
             FROM support_conversations c WHERE c.guest_identity_hash=$1
             AND c.expires_at>now() FOR UPDATE",
        )
        .bind(hash.as_slice())
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        if let (Some(user), Some((source, true))) = (user, existing_guest) {
            let target = user_chat(tx, user, existing_user).await?;
            // Merge actual history, preserving original sender scope and receipts.
            sqlx::query("UPDATE support_messages SET conversation_id=$1 WHERE conversation_id=$2")
                .bind(target)
                .bind(source)
                .execute(&mut **tx)
                .await
                .map_err(unavailable)?;
            sqlx::query("INSERT INTO support_guest_claims(guest_identity_hash,user_id,conversation_id) VALUES($1,$2,$3)")
                .bind(hash.as_slice()).bind(user).bind(target).execute(&mut **tx).await.map_err(unavailable)?;
            sqlx::query("DELETE FROM support_conversations WHERE id=$1")
                .bind(source)
                .execute(&mut **tx)
                .await
                .map_err(unavailable)?;
            return Ok(Some(target));
        }
        if user.is_none() {
            if let Some((id, has_history)) = existing_guest {
                return Ok((create || has_history).then_some(id));
            }
            if !create {
                return Ok(None);
            }
            return sqlx::query_scalar("INSERT INTO support_conversations(guest_identity_hash,guest_alias,expires_at) VALUES($1,$2,now()+INTERVAL '30 days') RETURNING id")
                .bind(hash.as_slice()).bind(alias(hash)).fetch_one(&mut **tx).await.map(Some).map_err(unavailable);
        }
    }

    if let Some(user) = user {
        if create {
            return user_chat(tx, user, existing_user).await.map(Some);
        }
        return Ok(existing_user
            .filter(|(_, history)| *history)
            .map(|(id, _)| id));
    }
    Err(SupportError::Denied)
}
