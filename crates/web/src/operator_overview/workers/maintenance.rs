use crate::worker_runtime::{Observation, Outcome};
use std::fmt::Write;
use tor_recommendations::repositories::feedback::MaintenanceError;

fn description(outcome: Outcome, cause: Option<MaintenanceError>) -> &'static str {
    match cause {
        Some(MaintenanceError::PoolTimeout) => "Истекло время ожидания соединения",
        Some(MaintenanceError::PoolClosed) => "Пул соединений закрыт",
        Some(MaintenanceError::LockTimeout) => "Блокировка PostgreSQL недоступна",
        Some(MaintenanceError::QueryCanceled) => "PostgreSQL отменил запрос",
        Some(MaintenanceError::Database) => "Ошибка обращения к PostgreSQL",
        Some(MaintenanceError::Invalid) => "Недопустимый размер пакета",
        Some(MaintenanceError::InvalidResult) => "Некорректный счётчик обработанных строк",
        None => match outcome {
            Outcome::Timeout => "Истекло время выполнения цикла",
            Outcome::Pending => "Нужен повторный проход, удалённых строк нет",
            Outcome::Progress => "Есть продвижение",
            Outcome::Idle => "Нет доступной работы",
            Outcome::Failure => "Ошибка выполнения",
            Outcome::Retry => "Нужна повторная попытка",
        },
    }
}

pub(super) fn render(html: &mut String, row: &Observation) {
    if let (Some(outcome), Some(elapsed), Some(delay)) = (row.outcome, row.duration, row.delay) {
        write!(
            html,
            "<dl><dt>Результат последнего цикла</dt><dd>{}</dd>
             <dt>Время выполнения</dt><dd>{} мс</dd>
             <dt>Пауза после цикла</dt><dd>{} мс</dd></dl>",
            description(outcome, row.cause),
            elapsed.as_millis(),
            delay.as_millis(),
        )
        .expect("write String");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn distinguishes_pool_lock_and_process_deadlines_without_raw_errors() {
        let mut row = Observation {
            outcome: Some(Outcome::Timeout),
            duration: Some(Duration::from_millis(251)),
            delay: Some(Duration::from_secs(5)),
            ..Observation::EMPTY
        };
        for (cause, expected) in [
            (None, "время выполнения цикла"),
            (Some(MaintenanceError::PoolTimeout), "ожидания соединения"),
            (Some(MaintenanceError::LockTimeout), "Блокировка PostgreSQL"),
        ] {
            row.cause = cause;
            let mut html = String::new();
            render(&mut html, &row);
            assert!(html.contains(expected));
            assert!(html.contains("251 мс"));
            assert!(html.contains("5000 мс"));
        }
    }
}
