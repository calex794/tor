//! Server-rendered controls for future external delivery cadence.
use super::{account::settings::{self, SettingsTab}, escape_html};
use axum::response::Html;
use std::fmt::Write as _;
use tor_social::repositories::notifications::NotificationPreference;

fn kind_controls(kinds: Option<&[NotificationPreference]>, csrf: &str, saved: bool) -> String {
    let Some(kinds) = kinds.filter(|kinds| !kinds.is_empty()) else {
        return "<section class=\"book-section-card\"><h2>Типы уведомлений</h2><p role=\"status\">Настройки типов временно недоступны.</p></section>".to_owned();
    };
    let mut html = String::from(r#"<section class="book-section-card notifications-settings-card"><div class="notifications-settings-card__body"><h2>Типы уведомлений</h2><p>Какие события показывать в уведомлениях сайта.</p>"#);
    if saved {
        html.push_str(r#"<p class="notifications-settings-card__saved" role="status">Настройки уведомлений сохранены.</p>"#);
    }
    write!(html, r#"<form method="post" action="/notifications/preferences" data-settings-save-form><input type="hidden" name="csrf_token" value="{}"><div class="notifications-preferences-grid">"#, escape_html(csrf)).expect("String");
    for preference in kinds {
        let checked = if preference.enabled { " checked" } else { "" };
        write!(html, r#"<label class="notifications-switch"><input class="notifications-switch__input" type="checkbox" name="pref_{}" value="on"{checked}><span class="notifications-switch__text"><strong>{}</strong><small>{}</small></span></label>"#,
            escape_html(preference.kind), escape_html(preference.label), escape_html(preference.description)).expect("String");
    }
    html.push_str(r#"</div><div class="notifications-settings-card__actions"><button class="ui-button ui-button--primary" type="submit">Сохранить изменения</button></div></form></div></section>"#);
    html
}
use tor_reading::services::{
    notification_preferences::DeliveryMode, notification_send_time::PreferredSendHour,
};

pub fn delivery_preferences_page(
    mode: DeliveryMode,
    csrf: &str,
    smart_hour: Option<PreferredSendHour>,
    email_opted_in: bool,
    proof_mail_enabled: bool,
    kinds: Option<&[NotificationPreference]>,
    kinds_saved: bool,
) -> Html<String> {
    let checked = |choice: DeliveryMode| if choice == mode { " checked" } else { "" };
    let smart_estimate = if mode != DeliveryMode::SmartTime {
        String::new()
    } else if let Some(hour) = smart_hour.filter(|hour| hour.is_reliable()) {
        format!(
            "<p class=\"auth-form__help\">По подтверждённым первым чтениям предварительная оценка: {:02}:00 UTC ({} событий). Это не расписание активной отправки.</p>",
            hour.hour_utc, hour.observed_starts
        )
    } else {
        "<p class=\"auth-form__help\">Пока недостаточно подтверждённых начал чтения для выбора часа. Отправка не настроена.</p>".to_owned()
    };
    let email_controls = if email_opted_in {
        format!(
            r#"<p class="auth-form__help">Адрес email подтверждён для уведомлений о главах. Отправка пока не подключена.</p>
<form method="post" action="/me/notification-email/revoke" class="auth-form">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button ui-button--ghost" type="submit">Отозвать согласие на email</button>
</form>"#,
            escape_html(csrf)
        )
    } else if proof_mail_enabled {
        format!(
            r#"<p class="auth-form__help">Для получения уведомлений отдельно подтвердите адрес email вашей учётной записи. Никакие уведомления о книгах до включения отправителя не посылаются.</p>
<form method="post" action="/me/notification-email/request" class="auth-form">
<input type="hidden" name="csrf_token" value="{0}">
<button class="ui-button ui-button--primary" type="submit">Отправить код подтверждения email</button>
</form>
<form method="post" action="/me/notification-email/confirm" class="auth-form">
<input type="hidden" name="csrf_token" value="{0}">
<label>Код из письма <input class="ui-input" type="text" name="proof_code" minlength="43" maxlength="43" required autocomplete="off" spellcheck="false"></label>
<label class="notification-email-consent"><input type="checkbox" name="email_opt_in" value="on" required><span>Я согласен получать email-уведомления о новых главах.</span></label>
<button class="ui-button ui-button--primary" type="submit">Подтвердить email и согласие</button>
</form>"#,
            escape_html(csrf)
        )
    } else {
        "<p class=\"auth-form__help\">Подтверждение email пока не подключено. Существующий адрес профиля не является согласием на рассылку.</p>".to_owned()
    };
    let content = format!(
        r#"{kind_controls}<section class="book-section-card notification-preferences-card"><h2>Периодичность внешней доставки новых глав</h2>
<p>Ваша лента бесплатных и платных глав доступна в <a href="/me/library#new-chapters">библиотеке</a> независимо от этих настроек.</p>
<form method="post" action="/me/notification-settings" class="auth-form" data-settings-save-form>
<input type="hidden" name="csrf_token" value="{csrf}">
<fieldset class="notification-delivery-choices">
<legend>Будущая внешняя доставка</legend>
<label><input type="radio" name="delivery_mode" value="immediate"{immediate}><span>Сразу после выхода главы</span></label>
<label><input type="radio" name="delivery_mode" value="smart_time"{smart}><span>В удобное время</span></label>
<label><input type="radio" name="delivery_mode" value="daily_digest"{daily}><span>Ежедневная сводка</span></label>
<label><input type="radio" name="delivery_mode" value="disabled"{disabled}><span>Отключено</span></label>
</fieldset>
{smart_estimate}
<p class="auth-form__help">Внешняя рассылка пока не подключена: уведомления о книгах не отправляются. Выбор сохраняется для будущей доставки и не заменяет разрешение на конкретный канал.</p>
<button class="ui-button ui-button--primary" type="submit">Сохранить настройки</button>
</form></section>
<section class="book-section-card"><h2>Канал: электронная почта</h2>
{email_controls}
</section>"#,
        kind_controls = kind_controls(kinds, csrf, kinds_saved),
        csrf = escape_html(csrf),
        smart_estimate = smart_estimate,
        email_controls = email_controls,
        immediate = checked(DeliveryMode::Immediate),
        smart = checked(DeliveryMode::SmartTime),
        daily = checked(DeliveryMode::DailyDigest),
        disabled = checked(DeliveryMode::Disabled),
    );
    settings::render(SettingsTab::Notifications, csrf, &content)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(mode: DeliveryMode, csrf: &str, hour: Option<PreferredSendHour>, opted_in: bool, proof: bool) -> Html<String> {
        delivery_preferences_page(mode, csrf, hour, opted_in, proof, None, false)
    }

    #[test]
    fn types_are_actor_projection_and_unavailable_does_not_render_empty_save() {
        let types = [
            NotificationPreference { kind: "mail", label: "<mail>", description: "Messages", enabled: true },
            NotificationPreference { kind: "friendship", label: "Friends", description: "Requests", enabled: false },
        ];
        let html = delivery_preferences_page(DeliveryMode::Disabled, "<csrf>", None, false, false, Some(&types), true).0;
        assert!(html.contains("name=\"pref_mail\" value=\"on\" checked"));
        assert!(html.contains("name=\"pref_friendship\" value=\"on\">"));
        assert!(html.contains("&lt;mail&gt;"));
        assert!(!html.contains("<mail>"));
        assert!(html.contains("action=\"/notifications/preferences\" data-settings-save-form"));
        assert!(html.contains("Настройки уведомлений сохранены."));
        let unavailable = render(DeliveryMode::Disabled, "csrf", None, false, false).0;
        assert!(unavailable.contains("Настройки типов временно недоступны."));
        assert!(!unavailable.contains("action=\"/notifications/preferences\""));
    }

    #[test]
    fn c_17_preferences_form_is_safe_and_does_not_claim_delivery() {
        let html =
            render(DeliveryMode::DailyDigest, "<bad>", None, false, false).0;
        assert!(html.contains("value=\"daily_digest\" checked"));
        assert_eq!(
            html.matches("type=\"radio\" name=\"delivery_mode\"")
                .count(),
            4
        );
        assert!(html.contains("notification-preferences-card"));
        assert!(html.contains("<span>Ежедневная сводка</span>"));
        assert!(!html.contains("value=\"immediate\" checked"));
        assert!(!html.contains("value=\"smart_time\" checked"));
        assert!(!html.contains("value=\"disabled\" checked"));
        assert!(html.contains("value=\"&lt;bad&gt;\""));
        assert!(!html.contains("<bad>"));
        assert!(html.contains("пока не подключена"));
        assert!(html.contains("/me/library#new-chapters"));
        let trusted = r#"<script src="/assets/appearance.js"></script>"#;
        assert_eq!(html.matches(trusted).count(), 1);
        assert!(!html.replacen(trusted, "", 1).contains("<script"));
        let smart =
            render(DeliveryMode::SmartTime, "csrf", None, false, false).0;
        assert!(smart.contains("value=\"smart_time\" checked"));
        assert!(!smart.contains("value=\"daily_digest\" checked"));
        assert!(smart.contains("недостаточно подтверждённых"));
        let mut buckets = [0; 24];
        buckets[18] = 8;
        let reliable =
            tor_reading::services::notification_send_time::choose_preferred_hour(&buckets);
        let with_hour = render(
            DeliveryMode::SmartTime,
            "csrf",
            Some(reliable),
            false,
            false,
        )
        .0;
        assert!(with_hour.contains("18:00 UTC"));
        assert!(with_hour.contains("не расписание активной отправки"));
        let disabled =
            render(DeliveryMode::Disabled, "csrf", None, false, false).0;
        assert!(disabled.contains("value=\"disabled\" checked"));
        let opt_in =
            render(DeliveryMode::Immediate, "csrf", None, true, false).0;
        assert!(opt_in.contains("Отозвать согласие"));
        let proof = render(DeliveryMode::Disabled, "csrf", None, false, true).0;
        assert!(proof.contains("/me/notification-email/confirm"));
        assert!(proof.contains("name=\"email_opt_in\" value=\"on\" required"));
        let trusted = r#"<script src="/assets/appearance.js"></script>"#;
        assert_eq!(proof.matches(trusted).count(), 1);
        assert!(!proof.replacen(trusted, "", 1).contains("<script"));
    }
}
