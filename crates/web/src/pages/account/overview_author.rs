//! Account overview of existing opening facts and personal net earnings.
use std::fmt::Write as _;
use tor_commerce::repositories::creator_finance::CreatorOverviewIncome;
use super::super::escape_html;

fn pc(minor: i64) -> String {
    format!("{} PC", crate::pc_amount::amount(minor))
}

pub(crate) fn overview_author_metrics(
    opens: Option<i64>,
    income: Option<&CreatorOverviewIncome>,
    days: u16,
) -> String {
    if opens.is_none() && income.is_none() {
        return String::new();
    }
    let mut html = String::from(r#"<section class="me-home-panel me-home-author" aria-labelledby="me-author-title"><h2 id="me-author-title">Авторские показатели</h2><dl class="me-home-metrics">"#);
    if let Some(opens) = opens {
        write!(html, r#"<div class="me-home-metric" data-author-metric="opens"><dt>Открытия глав сегодня (UTC)</dt><dd>{opens}</dd></div>"#).expect("String");
    }
    if let Some(income) = income {
        write!(html, r#"<div class="me-home-metric" data-author-metric="today"><dt>Доход сегодня</dt><dd>{}</dd></div><div class="me-home-metric" data-author-metric="month"><dt>Доход за месяц</dt><dd>{}</dd></div>"#,
            pc(income.today_minor), pc(income.month_minor)).expect("String");
    }
    html.push_str("</dl>");
    if let Some(income) = income.filter(|i| !i.daily.is_empty() && i.daily.len() == usize::from(days)) {
        render_graph(&mut html, income, days);
    }
    html.push_str("</section>");
    html
}

fn render_graph(html: &mut String, income: &CreatorOverviewIncome, days: u16) {
    html.push_str(r#"<form method="get" action="/me" class="me-income-periods" aria-label="Период дохода">"#);
    for period in [7, 14, 30, 90] {
        let selected = if period == days { "true" } else { "false" };
        write!(html, r#"<button type="submit" class="ui-button ui-button--ghost ui-button--small" name="income_days" value="{period}" aria-pressed="{selected}">{period} дн.</button>"#).expect("String");
    }
    html.push_str(r#"</form><p class="caption">Начисления от глав за вычетом фактических возвратов и обменов; календарные дни UTC.</p><svg class="me-income-graph" viewBox="0 0 450 122" role="img" aria-label="Доход по дням" preserveAspectRatio="xMidYMid meet">"#);
    // Integer-only normalization: support negative values and zero-only periods.
    let max = income.daily.iter().map(|(_, v)| i128::from(*v)).max().unwrap_or(0).max(0);
    let min = income.daily.iter().map(|(_, v)| i128::from(*v)).min().unwrap_or(0).min(0);
    let range = (max-min).max(1);
    let y = |v: i128| 4 + (max-v)*112/range;
    let base = y(0);
    let step = 450 / i128::from(days);
    let width = (step-2).max(1);
    write!(html, r#"<line x1="0" x2="450" y1="{base}" y2="{base}" stroke="currentColor" stroke-opacity=".35"/>"#).expect("String");
    for (index, (day, value)) in income.daily.iter().enumerate() {
        let x = index as i128 * step + 1;
        let endpoint = y(i128::from(*value));
        let top = endpoint.min(base);
        let height = (endpoint-base).abs();
        if height > 0 {
            write!(html, r#"<rect x="{x}" y="{top}" width="{width}" height="{height}" rx="1" fill="currentColor"><title>{}: {}</title></rect>"#, escape_html(day), pc(*value)).expect("String");
        }
    }
    html.push_str("</svg>");
    let first = escape_html(&income.daily[0].0);
    let last = escape_html(&income.daily[income.daily.len()-1].0);
    write!(html, r#"<div class="me-income-axis"><span>{first}</span><span>{last}</span></div><details class="me-income-values"><summary>Значения по дням</summary><table><thead><tr><th scope="col">Дата (UTC)</th><th scope="col">Доход</th></tr></thead><tbody>"#).expect("String");
    for (day, value) in &income.daily {
        write!(html, "<tr><td>{}</td><td>{}</td></tr>", escape_html(day), pc(*value)).expect("String");
    }
    html.push_str("</tbody></table></details>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_has_no_author_block_and_finance_history_is_independent() {
        assert!(overview_author_metrics(None, None, 7).is_empty());
        let author = overview_author_metrics(Some(0), None, 7);
        assert!(author.contains("Открытия глав сегодня"));
        assert!(!author.contains("me-income-graph"));
        let income = CreatorOverviewIncome {
            today_minor: -10,
            month_minor: 190,
            daily: vec![("2027-01-01".into(), 200), ("2027-01-02".into(), -10),
                        ("2027-01-03".into(), 0), ("2027-01-04".into(), 0),
                        ("2027-01-05".into(), 0), ("2027-01-06".into(), 0),
                        ("2027-01-07".into(), 0)],
        };
        let html = overview_author_metrics(None, Some(&income), 7);
        assert!(!html.contains("data-author-metric=\"opens\""));
        assert!(html.contains("-0,10 PC"));
        assert!(html.contains("1,90 PC"));
        assert!(html.contains("value=\"7\" aria-pressed=\"true\""));
        assert_eq!(html.matches("<rect ").count(), 2);
        assert_eq!(html.matches("<tr><td>").count(), 7);
        assert!(!html.contains("style="));
    }
}
