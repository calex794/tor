//! Explicit operator-only, bounded read-only historical notification inventory.
#![forbid(unsafe_code)]

use sqlx::postgres::PgPoolOptions;
use std::{process::ExitCode, time::Duration};
use tor_social::repositories::notifications::{LegacyNotificationAuditBatch, PgNotifications};

const USAGE: &str =
    "usage: notification_privacy_audit watermark | scan <after_id> <through_id> <1-1000>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Watermark,
    Scan {
        after_id: i64,
        through_id: i64,
        limit: u16,
    },
}

fn parse(args: &[String]) -> Result<Command, &'static str> {
    match args {
        [command] if command == "watermark" => Ok(Command::Watermark),
        [command, after, through, limit] if command == "scan" => {
            let after_id = after.parse::<i64>().map_err(|_| USAGE)?;
            let through_id = through.parse::<i64>().map_err(|_| USAGE)?;
            let limit = limit.parse::<u16>().map_err(|_| USAGE)?;
            if after_id < 0 || through_id < after_id || !(1..=1000).contains(&limit) {
                return Err(USAGE);
            }
            Ok(Command::Scan {
                after_id,
                through_id,
                limit,
            })
        }
        _ => Err(USAGE),
    }
}

fn batch_line(batch: LegacyNotificationAuditBatch, through_id: i64) -> String {
    let cursor = batch
        .last_scanned_id
        .map_or_else(|| "null".to_owned(), |id| id.to_string());
    let complete = batch.last_scanned_id.is_none() || batch.last_scanned_id == Some(through_id);
    format!(
        "{{\"through_id\":{through_id},\"last_scanned_id\":{cursor},\"scanned\":{},\"marked\":{},\"actor_event_matched\":{},\"unmatched\":{},\"complete\":{complete}}}",
        batch.scanned,
        batch.marked,
        batch.actor_event_matched,
        batch.marked - batch.actor_event_matched,
    )
}

async fn run(command: Command, url: &str) -> Result<String, &'static str> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect(url)
        .await
        .map_err(|_| "database connection unavailable")?;
    let notifications = PgNotifications::new(pool);
    match command {
        Command::Watermark => {
            let through_id = notifications
                .legacy_notification_audit_high_watermark()
                .await
                .map_err(|_| "watermark unavailable")?;
            Ok(format!("{{\"through_id\":{through_id}}}"))
        }
        Command::Scan {
            after_id,
            through_id,
            limit,
        } => {
            let batch = notifications
                .audit_legacy_notification_batch(after_id, through_id, limit)
                .await
                .map_err(|_| "audit page unavailable; retain the prior cursor")?;
            Ok(batch_line(batch, through_id))
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = match parse(&args) {
        Ok(command) => match std::env::var("TOR_NOTIFICATION_AUDIT_DATABASE_URL") {
            Ok(url) if !url.is_empty() => run(command, &url).await,
            _ => Err("explicit audit database configuration required"),
        },
        Err(error) => Err(error),
    };
    match result {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("NOTIFICATION_AUDIT_REFUSED: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(args: &[&str]) -> Result<Command, &'static str> {
        parse(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn exact_arguments_and_bounds() {
        assert_eq!(command(&["watermark"]), Ok(Command::Watermark));
        assert_eq!(
            command(&["scan", "0", "123", "1000"]),
            Ok(Command::Scan {
                after_id: 0,
                through_id: 123,
                limit: 1000,
            })
        );
        for args in [
            &[][..],
            &["watermark", "extra"][..],
            &["repair", "0", "123", "1"][..],
            &["scan", "-1", "123", "1"][..],
            &["scan", "5", "4", "1"][..],
            &["scan", "0", "123", "0"][..],
            &["scan", "0", "123", "1001"][..],
            &["scan", "0", "invalid", "1"][..],
        ] {
            assert_eq!(command(args), Err(USAGE));
        }
    }

    #[test]
    fn only_aggregate_counts_and_private_cursor_are_rendered() {
        let batch = LegacyNotificationAuditBatch {
            last_scanned_id: Some(5),
            scanned: 4,
            marked: 3,
            actor_event_matched: 1,
        };
        assert_eq!(
            batch_line(batch, 9),
            r#"{"through_id":9,"last_scanned_id":5,"scanned":4,"marked":3,"actor_event_matched":1,"unmatched":2,"complete":false}"#
        );
        assert!(batch_line(batch, 5).ends_with("\"complete\":true}"));
    }

    #[tokio::test]
    #[ignore = "requires isolated TEST_DATABASE_URL ending /tor_ci"]
    async fn operator_example_uses_real_pg_and_bounded_empty_interval() {
        let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG");
        assert!(url.ends_with("/tor_ci"), "live database forbidden");
        let line = run(Command::Watermark, &url).await.unwrap();
        let through_id = line
            .strip_prefix("{\"through_id\":")
            .unwrap()
            .strip_suffix('}')
            .unwrap()
            .parse::<i64>()
            .unwrap();
        assert!(through_id >= 0);
        let empty = run(
            Command::Scan {
                after_id: through_id,
                through_id,
                limit: 1,
            },
            &url,
        )
        .await
        .unwrap();
        assert_eq!(
            empty,
            format!(
                "{{\"through_id\":{through_id},\"last_scanned_id\":null,\"scanned\":0,\"marked\":0,\"actor_event_matched\":0,\"unmatched\":0,\"complete\":true}}"
            )
        );
    }
}
