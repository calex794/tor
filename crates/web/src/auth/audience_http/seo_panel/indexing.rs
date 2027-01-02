//! Provider reports have different scopes; never convert a sample to coverage.
use crate::pages;
use std::fmt::Write;
use tor_search::{
    domain::seo_analytics::{IndexObservation, IndexRecord, Provider},
    SearchError,
};

fn state(row: &IndexRecord) -> &'static str {
    match row.state.as_str() {
        "available" => "получено",
        "running" => "выполняется",
        "interrupted" => "прервано",
        "no_data" => "нет данных",
        "error" => match row.last_error.as_deref() {
            Some("rate_limited") => "лимит API",
            Some("authorization") => "нет доступа к кабинету",
            _ => "ошибка получения",
        },
        _ => "неизвестно",
    }
}

pub(super) fn render(
    out: &mut String,
    provider: Provider,
    result: Result<Vec<IndexRecord>, SearchError>,
) {
    out.push_str("<h2>Автоматические измерения индексации</h2>");
    let Ok(rows) = result else {
        out.push_str("<p>Отчёт недоступен.</p>");
        return;
    };
    let Some(latest) = rows.first() else {
        out.push_str("<p>Нет наблюдений по текущему источнику FLOW. Подключение и отдельный допуск необходимы.</p>");
        return;
    };
    write!(
        out,
        "<p>Источник {} · {}. Последняя попытка {} UTC · {}.</p>",
        provider.key(),
        pages::escape_html(&latest.origin),
        pages::escape_html(&latest.measured),
        state(latest)
    )
    .unwrap();
    let mut available = rows.iter().filter(|r| r.observation.is_some());
    let Some(row) = available.next() else {
        out.push_str("<p>Подтверждённое измерение отсутствует.</p>");
        return;
    };
    if row.age_seconds > 14 * 86400 || row.age_seconds < 0 {
        out.push_str("<p role=alert>Последнее измерение устарело или его время некорректно.</p>");
        return;
    }
    write!(
        out,
        "<p>Последнее полученное измерение {} UTC.</p>",
        pages::escape_html(&row.measured)
    )
    .unwrap();
    match row.observation.as_ref() {
        Some(IndexObservation::YandexHost {
            provider_day,
            in_search,
        }) => {
            write!(out, "<h3>Яндекс: страницы всего хоста в поиске</h3><p>{in_search} · дата поисковика {}. Не только карты глав.</p>",
                pages::escape_html(provider_day)).unwrap();
            if let Some(previous) = available.find_map(|old| match &old.observation {
                Some(IndexObservation::YandexHost {
                    provider_day: day,
                    in_search: count,
                }) if day < provider_day => Some((day, *count)),
                _ => None,
            }) {
                let delta = *in_search as i64 - previous.1 as i64;
                write!(
                    out,
                    "<p>Изменение с {}: {delta:+} страниц.</p>",
                    pages::escape_html(previous.0)
                )
                .unwrap();
                if delta < 0 {
                    out.push_str("<p role=alert>Число страниц хоста в поиске снизилось. Проверьте причины исключения.</p>");
                }
            }
        }
        Some(IndexObservation::GoogleSample {
            generation,
            revision,
            selected,
            indexed,
            alternate,
            excluded,
            unknown,
            skipped,
        }) => {
            write!(out, "<h3>Google: выборочные проверки глав</h3><p>Поколение {generation}, ревизия {revision}. Выбрано {selected}, проверено {}.</p><p>В индексе по нашему canonical: {indexed}. Другой canonical: {alternate}. Исключены / ошибка: {excluded}. Неизвестный ответ: {unknown}. Исключены до запроса по текущей политике: {skipped}.</p><p>До 12 URL в сутки из ограниченных диапазонов ID, не статистически репрезентативная выборка. Не пересчитывать в общее количество страниц и не сравнивать как равные наборы URL. Не проверка live-страницы.</p>", selected-skipped).unwrap();
        }
        None => (),
    }
}
