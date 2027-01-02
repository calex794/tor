//! Only numeric/closed-enum diagnostic values enter the existing operator UI.
use tor_search::repositories::indexnow_diagnostics::IndexNowDiagnostics;

pub(crate) fn summary(value: Option<&IndexNowDiagnostics>) -> String {
    let Some(value) = value else {
        return "Очередь IndexNow: нет измерения.".to_owned();
    };
    let capped = |count: i64| {
        if count >= 1001 {
            "1001+".to_owned()
        } else {
            count.max(0).to_string()
        }
    };
    let overdue = value
        .oldest_due_seconds
        .map(|seconds| format!("{} с после срока", seconds.max(0)))
        .unwrap_or_else(|| "нет наступивших заданий".to_owned());
    let outcome = match value.last_outcome.as_deref() {
        Some("accepted") => "принято провайдером",
        Some("key_pending") => "ключ ожидает проверки провайдером",
        Some("key_unavailable") => "HTTPS-файл ключа недоступен или не совпадает",
        Some("retry") => "повтор",
        Some("uncertain") => "ответ потерян; запланирован автоматический повтор",
        Some("recovering") => "истекла аренда; ожидается автоматическое восстановление",
        Some("sending") => "отправка выполняется",
        Some("rejected") => "отказ",
        _ => "нет наблюдения",
    };
    let status = value
        .last_http_status
        .map(|code| code.to_string())
        .unwrap_or_else(|| "нет HTTP-кода".to_owned());
    let pause = if value.sender_pause_seconds == i64::MAX {
        "до проверки администратором".to_owned()
    } else {
        format!("{} с", value.sender_pause_seconds)
    };
    let health =
        if value.pending_capped > 0 && value.failure_age_seconds.is_some_and(|age| age >= 86_400) {
            " Последовательность неуспешных попыток длится более суток; проверьте состояние."
        } else {
            ""
        };
    format!(
        "Все сохранённые типы URL, включая отключённые: ожидают {}; наступил срок {}; \
         самое старое наступившее задание: {}. Пауза отправителя: {}. \
         Последний результат: {} ({}); принятие уведомления не означает индексацию.{health}",
        capped(value.pending_capped),
        capped(value.due_capped),
        overdue,
        pause,
        outcome,
        status,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_capped_queue_are_not_confused_with_indexing() {
        assert!(summary(None).contains("нет измерения"));
        let value = IndexNowDiagnostics {
            pending_capped: 1001,
            due_capped: 2,
            oldest_due_seconds: Some(360),
            sender_pause_seconds: 120,
            last_http_status: Some(429),
            last_outcome: Some("retry".to_owned()),
            failure_age_seconds: Some(60),
        };
        let report = summary(Some(&value));
        for expected in ["1001+", "360 с", "120 с", "429", "не означает индексацию"]
        {
            assert!(report.contains(expected));
        }
        let indefinite = IndexNowDiagnostics {
            sender_pause_seconds: i64::MAX,
            ..value
        };
        assert!(summary(Some(&indefinite)).contains("до проверки администратором"));
        let prolonged = IndexNowDiagnostics {
            sender_pause_seconds: 3600,
            last_outcome: Some("uncertain".to_owned()),
            failure_age_seconds: Some(86_400),
            ..indefinite
        };
        let report = summary(Some(&prolonged));
        assert!(report.contains("автоматический повтор"));
        assert!(report.contains("более суток"));
    }
}
