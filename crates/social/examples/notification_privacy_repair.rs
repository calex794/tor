//! Explicit operator-only repair of previously reviewed notification snapshots.
#![forbid(unsafe_code)]

use sqlx::postgres::PgPoolOptions;
use std::{process::ExitCode, time::Duration};
use tor_social::repositories::notifications::{LegacyNotificationRepairBatch, PgNotifications};

const USAGE: &str =
    "usage: notification_privacy_repair apply-reviewed-batch <after_id> <through_id> <1-100> --backup-reviewed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Batch {
    after_id: i64,
    through_id: i64,
    limit: u16,
}

fn parse(args: &[String]) -> Result<Batch, &'static str> {
    let [action, after, through, limit, backup] = args else {
        return Err(USAGE);
    };
    if action != "apply-reviewed-batch" || backup != "--backup-reviewed" {
        return Err(USAGE);
    }
    let after_id = after.parse::<i64>().map_err(|_| USAGE)?;
    let through_id = through.parse::<i64>().map_err(|_| USAGE)?;
    let limit = limit.parse::<u16>().map_err(|_| USAGE)?;
    if after_id < 0 || through_id < after_id || !(1..=100).contains(&limit) {
        return Err(USAGE);
    }
    Ok(Batch {
        after_id,
        through_id,
        limit,
    })
}

fn batch_line(batch: LegacyNotificationRepairBatch, through_id: i64) -> String {
    let cursor = batch
        .last_scanned_id
        .map_or_else(|| "null".to_owned(), |id| id.to_string());
    let complete = batch.last_scanned_id.is_none() || batch.last_scanned_id == Some(through_id);
    format!(
        "{{\"through_id\":{through_id},\"last_scanned_id\":{cursor},\"scanned\":{},\"eligible\":{},\"repaired\":{},\"complete\":{complete}}}",
        batch.scanned, batch.eligible, batch.repaired,
    )
}

async fn run(batch: Batch, url: &str) -> Result<String, &'static str> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect(url)
        .await
        .map_err(|_| "database connection unavailable")?;
    let result = PgNotifications::new(pool)
        .repair_legacy_notification_batch(batch.after_id, batch.through_id, batch.limit)
        .await
        .map_err(|_| "repair not confirmed; retain the prior cursor")?;
    Ok(batch_line(result, batch.through_id))
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match parse(&args) {
        Ok(batch) => match std::env::var("TOR_NOTIFICATION_REPAIR_DATABASE_URL") {
            Ok(url) if !url.is_empty() => run(batch, &url).await,
            _ => Err("explicit repair database configuration required"),
        },
        Err(error) => Err(error),
    };
    match result {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("NOTIFICATION_REPAIR_REFUSED: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tor_social::{repositories::mail::PgMail, services::MailService};

    fn command(args: &[&str]) -> Result<Batch, &'static str> {
        parse(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn exact_confirmation_and_bounds() {
        let apply = "apply-reviewed-batch";
        let backup = "--backup-reviewed";
        assert_eq!(
            command(&[apply, "0", "123", "100", backup]),
            Ok(Batch {
                after_id: 0,
                through_id: 123,
                limit: 100,
            })
        );
        for args in [
            &[][..],
            &[apply, "0", "123", "1"][..],
            &[apply, "0", "123", "1", "--yes"][..],
            &[apply, "0", "123", "1", backup, "extra"][..],
            &["repair", "0", "123", "1", backup][..],
            &[apply, "-1", "123", "1", backup][..],
            &[apply, "5", "4", "1", backup][..],
            &[apply, "0", "123", "0", backup][..],
            &[apply, "0", "123", "101", backup][..],
            &[apply, "0", "invalid", "1", backup][..],
        ] {
            assert_eq!(command(args), Err(USAGE));
        }
    }

    #[test]
    fn output_is_aggregate_and_resumable() {
        let batch = LegacyNotificationRepairBatch {
            last_scanned_id: Some(5),
            scanned: 4,
            eligible: 3,
            repaired: 2,
        };
        assert_eq!(
            batch_line(batch, 9),
            r#"{"through_id":9,"last_scanned_id":5,"scanned":4,"eligible":3,"repaired":2,"complete":false}"#
        );
        assert!(batch_line(batch, 5).ends_with("\"complete\":true}"));
    }

    #[tokio::test]
    #[ignore = "requires isolated TEST_DATABASE_URL ending /tor_ci"]
    async fn operator_repairs_exact_snapshot_and_replay_is_noop() {
        let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG");
        assert!(url.ends_with("/tor_ci"), "live database forbidden");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut users = Vec::<i64>::new();
        for index in 0..2 {
            users.push(
                sqlx::query_scalar(
                    "INSERT INTO users(email_normalized,display_name,password_hash)
                     VALUES($1,'Repair fixture','$argon2id$fixture') RETURNING id",
                )
                .bind(format!("operator-repair-{nonce}-{index}@example.invalid"))
                .fetch_one(&pool)
                .await
                .unwrap(),
            );
        }
        let mail = MailService::new(PgMail::new(pool.clone()));
        let notices = PgNotifications::new(pool.clone());
        let conversation = mail.start(users[0], users[1]).await.unwrap();
        mail.send(
            users[0],
            conversation,
            "Keep private message",
            &format!("{123:043}"),
        )
            .await
            .unwrap();
        for _ in 0..12 {
            if notices.deliver_pending(100).await.unwrap() < 100 {
                break;
            }
        }
        let expected = notices.list(users[1], None, 50).await.unwrap();
        assert_eq!(expected.len(), 1);
        let id = expected[0].id;
        assert!(notices.mark_read(users[1], id).await.unwrap());
        let metadata = "SELECT (to_jsonb(n)-'title'-'body'-'url')::text
                        FROM user_notifications n WHERE id=$1";
        let before: String = sqlx::query_scalar(metadata)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE user_notifications SET title='old@example.invalid',
             body='old@example.invalid',url='/users/old%40example.invalid' WHERE id=$1",
        )
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        let batch = Batch {
            after_id: id - 1,
            through_id: id,
            limit: 1,
        };
        let audit = notices
            .audit_legacy_notification_batch(batch.after_id, id, 1)
            .await
            .unwrap();
        assert_eq!(
            (audit.scanned, audit.marked, audit.actor_event_matched),
            (1, 1, 1)
        );
        assert_eq!(
            run(batch, &url).await.unwrap(),
            format!(
                "{{\"through_id\":{id},\"last_scanned_id\":{id},\"scanned\":1,\"eligible\":1,\"repaired\":1,\"complete\":true}}"
            )
        );
        let after: String = sqlx::query_scalar(metadata)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(after, before);
        let row: (String, String, String) =
            sqlx::query_as("SELECT title,body,url FROM user_notifications WHERE id=$1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            row,
            (
                expected[0].title.clone(),
                expected[0].body.clone(),
                expected[0].url.clone()
            )
        );
        let audit = notices
            .audit_legacy_notification_batch(batch.after_id, id, 1)
            .await
            .unwrap();
        assert_eq!(
            (audit.scanned, audit.marked, audit.actor_event_matched),
            (1, 0, 0)
        );
        assert_eq!(
            run(batch, &url).await.unwrap(),
            format!(
                "{{\"through_id\":{id},\"last_scanned_id\":{id},\"scanned\":1,\"eligible\":0,\"repaired\":0,\"complete\":true}}"
            )
        );
        sqlx::query("DELETE FROM users WHERE id=ANY($1)")
            .bind(&users)
            .execute(&pool)
            .await
            .unwrap();
    }
}
