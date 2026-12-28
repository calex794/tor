//! S038: actor-only finance summary and navigation, with a separate bounded history.
use super::{pages, pc, CreatorFinanceTotals, FinanceTab, Html, Write};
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
    number: Option<i64>,
    details: &str,
) -> Html<String> {
    let menu = pages::account_navigation("/me/finance", csrf);
    let links = navigation(tab);
    let (key, kind, limit) = match tab {
        FinanceTab::Stats => ("stats", "покупки", 50),
        FinanceTab::Refunds => ("refunds", "покупки", 50),
        FinanceTab::Payouts => ("payouts", "заявки", 30),
    };
    let value = number.map(|n| n.to_string()).unwrap_or_default();
    let body = format!(
        r#"<section class="me-page tor-finance"><div class="container account-layout">{menu}
<div class="account-main">
<header class="ui-page-header"><div class="ui-page-header__content">

<h1 class="ui-page-header__title">Финансы автора</h1>
<p class="ui-page-header__text">В баланс входят PC в кошельке и авторские начисления. До подтверждения условий платёжного провайдера реальные перечисления отключены.</p>
</div></header>
<section aria-label="Сводка баланса">
<dl class="finance-totals">
<div class="book-section-card"><dt>Баланс кошелька</dt><dd><strong>{}</strong><small>Для покупок на сайте</small></dd></div>
<div class="book-section-card"><dt>Общий расчётный баланс</dt><dd><strong>{}</strong><small>Кошелёк и авторские начисления</small></dd></div>
<div class="book-section-card"><dt>Потенциально доступно к резерву</dt><dd><strong>{}</strong><small>После возвратов и удержаний</small></dd></div>
</dl>
<details class="book-section-card admin-report-disclosure finance-calculation">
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
<section class="me-section finance-operations" aria-label="Операции автора">{links}
<form method="get" class="finance-search">
<input type="hidden" name="tab" value="{key}">
<label for="finance-number">Номер {kind} среди последних {limit} операций</label>
<input id="finance-number" class="ui-input" name="number" inputmode="numeric" pattern="[0-9]+" maxlength="19" value="{value}">
<button class="ui-button" type="submit">Найти</button>
<a class="ui-button ui-button--ghost" href="/me/finance?tab={key}">Сбросить</a>
</form>
{details}</section>
<nav class="finance-related" aria-label="Связанные разделы">
<a href="/me/creators">Подписки на переводчиков</a>
<a href="/me/purchases">Мои приобретения</a>
<a href="/me/refunds/swap">Возвраты и обмены</a>
</nav>
</div></div></section>"#,
        pc(totals.wallet_balance_minor),
        pc(totals.combined_balance_minor),
        pc(totals.available_minor),
        pc(totals.gross_minor),
        pc(totals.reversed_minor),
        pc(totals.immature_minor),
        pc(totals.mature_minor),
        pc(totals.open_refund_hold_minor),
        pc(totals.reserved_minor),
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
             <label for=\"payout-pc\">Сумма резерва (PC)</label>\
             <input class=\"ui-input\" id=\"payout-pc\" name=\"amount_pc\" type=\"text\" \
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
