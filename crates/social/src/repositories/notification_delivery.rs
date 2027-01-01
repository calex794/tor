//! E-08/RET-R03: durable in-app projection of shared outbox events.
//! Keeping the consumer separate preserves the notification reader's size cap.
use super::super::mail::{blocked, pair_lock, unavailable};
use super::{actor_text, continuation};
use crate::domain::MailError;
use sqlx::PgPool;

pub(super) async fn pending(pool: &PgPool, limit: u16) -> Result<usize, MailError> {
    if !(1..=100).contains(&limit) {
        return Err(MailError::Invalid);
    }
    let mut processed = 0;
    for _ in 0..limit {
        let mut tx = pool.begin().await.map_err(unavailable)?;
        let event = sqlx::query_as::<_, (String, String, i64, i64, i64, Option<i64>)>(
            "SELECT e.id::text,e.event_type,
                    (e.payload->>'actor_user_id')::bigint,
                    (e.payload->>'recipient_user_id')::bigint,
                    (e.payload->>'object_id')::bigint,
                    (e.payload->>'frontier_chapter_id')::bigint
             FROM outbox_events e
             WHERE e.delivered_at IS NULL AND e.dead_at IS NULL
               AND e.next_attempt_at<=clock_timestamp()
               AND (e.lease_until IS NULL OR e.lease_until<=clock_timestamp())
               AND e.required_consumers @> ARRAY['user_notifications']::text[]
               AND e.event_type IN
                 ('social.mail.created','social.friendship.requested',
                  'social.friendship.accepted','social.friendship.removed',
                  'social.group_mail.created',
                  'social.group_creator_transfer.proposed',
                  'team.invitation.created','team.invitation.accepted','team.invitation.declined',
                  'team.application.requested','team.application.accepted','team.application.declined',
                  'reader.chapter.released','reader.chapter.updated',
                  'book.revenue.changed','book.owner.transferred','book.translator.invited',
                  'reader.continuation.requested')
               AND NOT EXISTS (
                 SELECT 1 FROM event_deliveries d
                 WHERE d.event_id=e.id AND d.consumer='user_notifications')
             ORDER BY e.created_at,e.id
             FOR UPDATE SKIP LOCKED LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let Some((event_id, kind, actor, recipient, object_id, frontier)) = event else {
            tx.commit().await.map_err(unavailable)?;
            break;
        };
        let financial = matches!(
            kind.as_str(),
            "book.revenue.changed" | "book.owner.transferred"
        );
        if financial {
            project_book_finance(&mut tx, &event_id).await?;
        }
        // One anonymous, deduplicated book-frontier signal is allowed only
        // while its intended recipient still owns the live book.
        let owner_demand = if kind == "reader.continuation.requested" {
            continuation::current(&mut tx, &event_id, recipient, object_id, frontier).await?
        } else {
            None
        };
        // A block committed before consumption suppresses the notification,
        // never the message. Valid actor/recipient membership is authoritative.
        let user_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE id=$1) AND
                    EXISTS(SELECT 1 FROM users WHERE id=$2)",
        )
        .bind(actor)
        .bind(recipient)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        // Use the same pair lock as send/block; a committed block cannot
        // race past an already-checked notification projection.
        let mut is_blocked = true;
        if user_exists && actor != recipient && actor > 0 && recipient > 0 {
            pair_lock(&mut tx, actor, recipient).await?;
            is_blocked = blocked(&mut tx, actor, recipient).await?;
        }
        let mut member = object_id == actor;
        if kind == "reader.continuation.requested" {
            member = owner_demand.is_some();
        } else if kind == "book.translator.invited" {
            member = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM book_translator_invitations i
                 JOIN books b ON b.id=i.book_id AND b.owner_user_id=i.owner_id
                 JOIN outbox_events e ON e.id=$4::uuid AND e.aggregate_kind='book_invitation'
                   AND e.aggregate_id=i.id
                 WHERE i.id=$1 AND i.owner_id=$2 AND i.recipient_id=$3 AND i.decision IS NULL
                   AND NOT b.admin_hold AND NOT b.is_deleted
                   AND b.visibility_status<>'blocked'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted'))",
            )
            .bind(object_id)
            .bind(actor)
            .bind(recipient)
            .bind(&event_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        } else if kind.starts_with("team.") {
            member = sqlx::query_scalar(concat!(
                "SELECT EXISTS(SELECT 1 FROM outbox_events e
                     JOIN translation_teams t ON t.id=e.aggregate_id
                     JOIN users sender ON sender.id=$2 AND sender.account_state='active'
                     JOIN users receiver ON receiver.id=$3 AND receiver.account_state='active'
                     WHERE e.id=$1::uuid AND ",
                super::team_source::team_notice_source!(),
                ")"
            ))
            .bind(&event_id)
            .bind(actor)
            .bind(recipient)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        } else if kind == "social.mail.created" {
            member = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM social_conversations
                 WHERE id=$1 AND $2 IN(user_low,user_high)
                   AND $3 IN(user_low,user_high) AND $2<>$3)",
            )
            .bind(object_id)
            .bind(actor)
            .bind(recipient)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        } else if kind == "social.group_mail.created" {
            // A departed member must not receive a delayed notification.
            // FOR SHARE serializes projection against member exit, and the
            // source message check binds this event to the actual sender.
            let status: Option<String> = sqlx::query_scalar(
                "SELECT m.status FROM social_group_members m
                 WHERE m.group_id=$1 AND m.user_id=$2
                   AND EXISTS(
                     SELECT 1 FROM social_group_messages msg
                     JOIN outbox_events e ON e.id=$4::uuid
                     WHERE msg.group_id=$1 AND msg.id=e.aggregate_id
                       AND msg.sender_id=$3)
                 FOR SHARE",
            )
            .bind(object_id)
            .bind(recipient)
            .bind(actor)
            .bind(&event_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?;
            member = status.as_deref() == Some("active");
        } else if kind == "reader.chapter.released" || kind == "reader.chapter.updated" {
            member = super::super::chapter_notifications::eligible_recipient(
                &mut tx, object_id, actor, recipient, &event_id,
            )
            .await?;
        } else if kind == "social.group_creator_transfer.proposed" {
            // Lock the group in a separate statement BEFORE checking
            // the offer. With READ COMMITTED, joining a locked group in
            // the offer query could use a stale, unlocked offer snapshot
            // after a concurrent revoke/decline/accept commits.
            // Every transfer mutation takes the group lock first.
            let group_locked = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM social_group_conversations WHERE id=$1 FOR SHARE",
            )
            .bind(object_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?
            .is_some();
            let mut pending: Option<i64> = None;
            if group_locked {
                pending = sqlx::query_scalar(
                    "SELECT t.id FROM social_group_creator_transfers t
                     JOIN social_group_conversations g ON g.id=t.group_id
                     JOIN social_group_members owner ON owner.group_id=t.group_id
                       AND owner.user_id=t.from_user_id AND owner.status='active'
                       AND owner.role='creator'
                     JOIN social_group_members member ON member.group_id=t.group_id
                       AND member.user_id=t.to_user_id AND member.status='active'
                     JOIN users sender ON sender.id=t.from_user_id
                       AND sender.account_state='active'
                     JOIN users receiver ON receiver.id=t.to_user_id
                       AND receiver.account_state='active'
                     JOIN outbox_events e ON e.id=$4::uuid AND e.aggregate_id=t.id
                     WHERE t.group_id=$1 AND t.from_user_id=$3 AND t.to_user_id=$2
                       AND t.state='pending' AND t.expires_at>clock_timestamp()
                     FOR SHARE OF t,owner,member,sender,receiver",
                )
                .bind(object_id)
                .bind(recipient)
                .bind(actor)
                .bind(&event_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(unavailable)?;
            }
            member = pending.is_some();
        }
        let allowed = if kind == "reader.continuation.requested" {
            owner_demand.is_some() && recipient > 0 && member
        } else {
            user_exists && !is_blocked && actor > 0 && recipient > 0 && actor != recipient && member
        };
        if !financial && allowed {
            let (category, title, body, url) = if kind == "reader.continuation.requested" {
                let signal = owner_demand.as_ref().expect("validated owner demand");
                let short_title: String = signal.title.chars().take(110).collect();
                (
                    "continuation_demand",
                    "Читатели ждут продолжения",
                    format!("Книга «{short_title}». Запросов на продолжение: {}. Подробнее — в статистике.", signal.waiting),
                    "/me/stats/continuations".to_owned(),
                )
            } else if kind == "book.translator.invited" {
                (
                    "book_invite",
                    "Приглашение в перевод",
                    "Вас пригласили стать переводчиком книги.".to_owned(),
                    "/notifications".to_owned(),
                )
            } else {
                let (name, handle): (Option<String>, Option<String>) = sqlx::query_as(
                    "SELECT CASE WHEN u.account_state='active'
                                  AND strpos(lower(u.display_name),u.email_normalized)=0
                                 THEN u.display_name END,
                            CASE WHEN u.account_state='active' THEN s.handle END
                     FROM users u LEFT JOIN account_settings s ON s.user_id=u.id
                     WHERE u.id=$1",
                )
                .bind(actor)
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
                actor_text::project(&kind, name.as_deref(), handle.as_deref(), Some(object_id))
                    .expect("event_type is closed by SQL")
            };
            sqlx::query(
                "INSERT INTO user_notifications
                   (recipient_user_id,actor_user_id,source_event_id,
                    kind,title,body,url,created_at)
                 SELECT $1,$2,e.id,$3,$4,$5,$6,e.created_at
                 FROM outbox_events e WHERE e.id=$7::uuid
                   AND NOT EXISTS (
                     SELECT 1 FROM user_notification_preferences p
                     WHERE p.user_id=$1 AND p.kind=$3 AND NOT p.enabled)
                 ON CONFLICT(source_event_id) DO NOTHING",
            )
            .bind(recipient)
            .bind((kind != "reader.continuation.requested").then_some(actor))
            .bind(category)
            .bind(title)
            .bind(body)
            .bind(url)
            .bind(&event_id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        sqlx::query(
            "INSERT INTO event_deliveries(consumer,event_id)
             VALUES('user_notifications',$1::uuid) ON CONFLICT DO NOTHING",
        )
        .bind(&event_id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        sqlx::query(
            "UPDATE outbox_events o SET delivered_at=clock_timestamp()
             WHERE o.id=$1::uuid AND NOT EXISTS(
                 SELECT 1 FROM unnest(o.required_consumers) AS required(consumer)
                 WHERE NOT EXISTS(
                     SELECT 1 FROM event_deliveries d
                     WHERE d.event_id=o.id AND d.consumer=required.consumer))",
        )
        .bind(&event_id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        processed += 1;
    }
    Ok(processed)
}

/// Financial notifications are system receipts, not messages from a user.
/// Check the immutable revision and transfer facts before projecting them.
// Transfer outbox recipients are the membership snapshot taken under the
// Book lock. Verify the immutable transfer and exact recipient dedupe key;
// a later membership edit must not erase a notice of an earlier transfer.
async fn project_book_finance(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    event_id: &str,
) -> Result<(), MailError> {
    sqlx::query(
        "INSERT INTO user_notifications
           (recipient_user_id,actor_user_id,source_event_id,kind,title,body,url,created_at)
         SELECT u.id,NULL,e.id,'book_finance',
                CASE WHEN t.new_owner_user_id=u.id THEN 'Вам передали книгу'
                     WHEN t.previous_owner_user_id=u.id THEN 'Вы передали книгу'
                     WHEN t.id IS NOT NULL THEN 'Изменился владелец книги'
                     ELSE 'Изменилась ваша доля' END,
                CASE WHEN t.id IS NOT NULL
                      AND u.id NOT IN (t.previous_owner_user_id,t.new_owner_user_id)
                     THEN format('Книга №%s. Владелец книги изменился.',e.aggregate_id)
                     ELSE format('Книга №%s. Ваша доля будущих доходов была %s%%, теперь %s%%.',
                                 e.aggregate_id,COALESCE(a.share_percent,0),COALESCE(b.share_percent,0))
                     END,
                '/books/' || e.aggregate_id,e.created_at
         FROM outbox_events e
         JOIN users u ON u.id=(e.payload->>'recipient_user_id')::bigint AND u.account_state='active'
         JOIN revenue_share_versions v ON v.book_id=e.aggregate_id
           AND v.revision::text=e.payload->>'revision' AND v.revision>1
         LEFT JOIN revenue_share_assignments a ON a.book_id=v.book_id
           AND a.revision=v.revision-1 AND a.user_id=u.id
         LEFT JOIN revenue_share_assignments b ON b.book_id=v.book_id
           AND b.revision=v.revision AND b.user_id=u.id
         LEFT JOIN book_owner_transfer_events t ON t.book_id=v.book_id AND t.share_revision=v.revision
         WHERE e.id=$1::uuid AND e.aggregate_kind='book' AND e.schema_version=1
           AND e.payload->>'object_id'=e.aggregate_id::text AND e.payload->>'actor_user_id'='0'
           AND ((e.event_type='book.owner.transferred' AND t.id IS NOT NULL
                 AND e.dedupe_key='book-transfer:' || v.book_id || ':' || v.revision || ':' || u.id)
             OR (e.event_type='book.revenue.changed' AND t.id IS NULL
                 AND COALESCE(a.share_percent,0)<>COALESCE(b.share_percent,0)))
         ON CONFLICT(source_event_id) DO NOTHING",
    )
    .bind(event_id)
    .execute(&mut **tx)
    .await
    .map_err(unavailable)?;
    Ok(())
}
