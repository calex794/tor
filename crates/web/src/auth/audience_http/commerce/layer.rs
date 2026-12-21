//! Separate paid Layer terms from direct-chapter finance and cash reversals.
use crate::pages::escape_html;
use std::fmt::Write;
use tor_commerce::repositories::book_sales::{LayerSalesPeriod, LayerSalesReport};

fn money(value: i64) -> String {
    format!("{} PC", crate::pc_amount::amount(value))
}

fn row(body: &mut String, label: &str, data: Option<LayerSalesPeriod>) {
    write!(body, "<tr><th scope=\"row\">{label}</th>").expect("String");
    let values = data.map(|p| {
        [
            p.prepaid.to_string(),
            money(p.prepaid_minor),
            p.lifetime.to_string(),
            money(p.lifetime_minor),
            p.refund_revocations.to_string(),
            p.chargeback_revocations.to_string(),
            p.fraud_revocations.to_string(),
            p.legal_revocations.to_string(),
        ]
    });
    for i in 0..8 {
        let value = values.as_ref().map_or("—", |v| v[i].as_str());
        write!(body, "<td>{value}</td>").expect("String");
    }
    body.push_str("</tr>");
}

pub(super) fn section(
    body: &mut String,
    days: i32,
    layer_id: Option<i64>,
    report: Option<&LayerSalesReport>,
) {
    let id = layer_id.map_or_else(String::new, |id| id.to_string());
    let title = report.map_or("Нет готовых данных", |r| r.title.as_str());
    write!(
        body,
        r#"<h2>Layer — {}</h2><form class="admin-report-filters" method="get" action="/odmen/audience/commerce">
        <input type="hidden" name="days" value="{days}">
        <div class="admin-report-field"><label for="layer-sales-id">ID пакета</label>
        <input class="ui-input" id="layer-sales-id" name="layer_id" type="number" min="1" value="{id}" required></div>
        <button class="ui-button" type="submit">Показать пакет</button></form>
        <p><a href="/odmen/audience/commerce?days={days}">Все пакеты</a></p>
        <p>Покупки — оплаченные периоды, включая продления, не число покупателей.
        Оборот — списания из кошелька в PC. Отзывы доступа считаются по дате отзыва;
        они не подтверждают возврат денег. Комиссии и авторские выплаты Layer не рассчитаны.</p>"#,
        escape_html(title)
    )
    .expect("String");
    if report.is_none_or(|r| r.current.is_none() || r.previous.is_none()) {
        body.push_str("<p role=\"status\">Сводка Layer недоступна или ожидает обработки.</p>");
    }
    body.push_str(r#"<div class="admin-table-scroll" role="region" tabindex="0" aria-label="Продажи Layer"><table class="admin-table--flow" data-testid="flow-layer-sales"><thead><tr><th scope="col">Период (UTC)</th><th scope="col">30 дней, покупок</th><th scope="col">30 дней, оборот</th><th scope="col">Бессрочных покупок</th><th scope="col">Бессрочные, оборот</th><th scope="col">Отзыв: возврат</th><th scope="col">Отзыв: chargeback</th><th scope="col">Отзыв: мошенничество</th><th scope="col">Отзыв: правовая блокировка</th></tr></thead><tbody>"#);
    row(body, "Текущий", report.and_then(|r| r.current));
    row(body, "Предыдущий", report.and_then(|r| r.previous));
    body.push_str("</tbody></table></div>");
}
