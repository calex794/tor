//! S038: actor-only finance summary and navigation, with a separate bounded history.
use super::{pages, rub, CreatorFinanceTotals, FinanceTab, Html, Write};
use tor_accounts::services::security::generate_session_token;

fn navigation(tab: FinanceTab) -> String {
    let mut links = String::from(r#"<nav class="ui-form-actions" aria-label="Разделы финансов">"#);
    for (key, name, section) in [
        ("stats", "Начисления", FinanceTab::Stats),
        ("refunds", "Возвраты", FinanceTab::Refunds),
        ("payouts", "Заявки", FinanceTab::Payouts),
    ] {
        let (style, current) = if section == tab {
            ("ui-button", r#" aria-current="page""#)
        } else {
            ("ui-button ui-button--ghost", "")
        };
        write!(
            links,
            r#"<a class="{style}" href="/me/finance?tab={key}"{current}>{name}</a>"#
        )
        .expect("String");
    }
    links.push_str("</nav>");
    links
}

pub(super) fn page(
    totals: &CreatorFinanceTotals,
    csrf: &str,
    tab: FinanceTab,
    details: &str,
) -> Html<String> {
    let menu = pages::account_navigation("/me/finance", csrf);
    let links = navigation(tab);
    let body = format!(
        r#"<section class="me-page"><div class="container account-layout">{menu}
<div class="account-main">
<header class="ui-page-header"><div class="ui-page-header__content">
<p class="ui-page-header__kicker">Личный кабинет</p>
<h1 class="ui-page-header__title">Финансы автора</h1>
<p class="ui-page-header__text">В баланс входят деньги в кошельке и авторские начисления. До подтверждения условий платёжного провайдера реальные перечисления отключены.</p>
</div></header>
<section aria-label="Сводка баланса">
<dl class="me-block-grid">
<div class="book-section-card"><dt>Баланс кошелька</dt><dd><strong>{}</strong></dd></div>
<div class="book-section-card"><dt>Общий расчётный баланс</dt><dd><strong>{}</strong></dd></div>
<div class="book-section-card"><dt>Потенциально доступно к резерву</dt><dd><strong>{}</strong></dd></div>
</dl>
<details class="book-section-card admin-report-disclosure">
<summary>Расчёт баланса и удержания</summary>
<p>Из доступной суммы исключены незрелые начисления, открытые возвраты и средства в резерве.</p>
<dl class="finance-breakdown">
<dt>Начислено до возвратов</dt><dd>{}</dd>
<dt>Подтверждённые возвраты</dt><dd>{}</dd>
<dt>Ещё не созрело</dt><dd>{}</dd>
<dt>Созревшие начисления</dt><dd>{}</dd>
<dt>Удержано под незавершённые возвраты</dt><dd>{}</dd>
<dt>Зарезервировано под заявки</dt><dd>{}</dd>
</dl></details></section>
<section class="me-section" aria-label="Операции автора">{links}{details}</section>
</div></div></section>"#,
        rub(totals.wallet_balance_minor),
        rub(totals.combined_balance_minor),
        rub(totals.available_minor),
        rub(totals.gross_minor),
        rub(totals.reversed_minor),
        rub(totals.immature_minor),
        rub(totals.mature_minor),
        rub(totals.open_refund_hold_minor),
        rub(totals.reserved_minor),
    );
    pages::private_account_layout("Финансы автора", "Личный учёт авторских начислений.", &body)
}

pub(super) fn reservation(
    totals: &CreatorFinanceTotals,
    csrf: &str,
    allow_requests: bool,
) -> String {
    if allow_requests && totals.available_minor > 0 {
        let key = generate_session_token();
        format!(
            "<form class=\"auth-form author-width\" method=\"post\" action=\"/me/finance\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <input type=\"hidden\" name=\"intent_key\" value=\"{}\">\
             <label for=\"payout-rub\">Сумма резерва, RUB (например, 100.50)</label>\
             <input class=\"ui-input\" id=\"payout-rub\" name=\"amount_rub\" type=\"text\" \
               inputmode=\"decimal\" maxlength=\"16\" required>\
             <button class=\"ui-button\" type=\"submit\">Создать заявку на резерв</button></form>",
            pages::escape_html(csrf),
            pages::escape_html(&key)
        )
    } else if allow_requests {
        "<p>Сейчас нет доступной суммы для резерва. Проверьте удержания в расчёте баланса и открытые заявки.</p>".to_owned()
    } else {
        "<p>Приём заявок на резервирование сейчас выключен. \
         Это не блокирует просмотр уже начисленного дохода.</p>"
            .to_owned()
    }
}
