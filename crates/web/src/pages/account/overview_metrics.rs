//! Compact, server-rendered overview facts; never substitute zero for failure.
use std::fmt::Write as _;

#[derive(Default)]
pub(crate) struct OverviewReaderMetrics {
    pub(crate) wallet_minor: Option<i64>,
    pub(crate) library_books: Option<i64>,
    pub(crate) unread_chapters: Option<i64>,
}

impl OverviewReaderMetrics {
    pub(crate) fn render(&self) -> String {
        let wallet = self.wallet_minor.map(|minor| format!("{} PC", crate::pc_amount::amount(minor)));
        let library = self.library_books.map(|value| value.to_string());
        let unread = self.unread_chapters.map(|value| value.to_string());
        let mut html = String::from(r#"<dl class="me-home-metrics" aria-label="Показатели читателя">"#);
        for (key, label, title, value) in [
            ("wallet", "Баланс кошелька", "Средства читательского кошелька, без ожидающих авторских начислений", wallet),
            ("library", "Книг в библиотеке", "Уникальные доступные книги библиотеки", library),
            ("unread", "Непрочитанные главы", "Опубликованные главы в сохранённых книгах без отметки завершения", unread),
        ] {
            let value = value.as_deref().unwrap_or("Недоступно");
            write!(html, r#"<div class="me-home-metric" data-overview-metric="{key}" title="{title}"><dt>{label}</dt><dd>{value}</dd></div>"#)
                .expect("String");
        }
        html.push_str("</dl>");
        html
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_minor_units_and_unknown_are_distinct_from_zero() {
        let html = OverviewReaderMetrics {
            wallet_minor: Some(12345),
            library_books: Some(0),
            unread_chapters: None,
        }.render();
        assert!(html.contains("123,45 PC"));
        assert!(html.contains("<dd>0</dd>"));
        assert!(html.contains("<dd>Недоступно</dd>"));
        assert_eq!(html.matches("data-overview-metric=").count(), 3);
        assert!(!html.contains("<a "));
        let unavailable = OverviewReaderMetrics::default().render();
        assert_eq!(unavailable.matches("<dd>Недоступно</dd>").count(), 3);
    }
}
