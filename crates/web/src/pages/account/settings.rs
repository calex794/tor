//! The single account settings shell. Existing POST commands are unchanged.
use super::section_tabs::{self, Current};
use axum::response::Html;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    Profile,
    Security,
    Notifications,
    Recommendations,
    Exclusions,
}

impl SettingsTab {
    pub(crate) fn parse(value: Option<&str>) -> Option<Self> {
        Some(match value.unwrap_or("profile") {
            "profile" => Self::Profile,
            "security" => Self::Security,
            "notifications" => Self::Notifications,
            "recommendations" => Self::Recommendations,
            "exclusions" => Self::Exclusions,
            _ => return None,
        })
    }

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Security => "security",
            Self::Notifications => "notifications",
            Self::Recommendations => "recommendations",
            Self::Exclusions => "exclusions",
        }
    }
}

pub(crate) fn render(tab: SettingsTab, csrf: &str, content: &str) -> Html<String> {
    let tabs = section_tabs::render(
        "Настройки аккаунта",
        &[
            ("profile", "Профиль", "/me/settings?tab=profile"),
            ("security", "Безопасность", "/me/settings?tab=security"),
            ("notifications", "Уведомления", "/me/settings?tab=notifications"),
            ("recommendations", "Рекомендации", "/me/settings?tab=recommendations"),
            ("exclusions", "Исключения", "/me/settings?tab=exclusions"),
        ],
        tab.key(),
        Current::Page,
    );
    let body = format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Настройки</h1></div></header><div class="account-settings-tabs">{tabs}</div><div class="account-settings-content">{content}</div>"#
    );
    super::private_account_layout(
        "Настройки",
        "Настройки учётной записи",
        &super::account_workspace("/me/settings", csrf, "account-settings-page", &body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_tab_selection_is_allowlisted() {
        assert_eq!(SettingsTab::parse(None), Some(SettingsTab::Profile));
        assert_eq!(SettingsTab::parse(Some("security")), Some(SettingsTab::Security));
        assert_eq!(SettingsTab::parse(Some("notifications")), Some(SettingsTab::Notifications));
        assert_eq!(SettingsTab::parse(Some("https://evil.invalid")), None);
        let html = render(SettingsTab::Security, "csrf", "<p>Body</p>").0;
        assert_eq!(html.matches("class=\"account-main\"").count(), 1);
        assert!(html.contains("href=\"/me/settings?tab=security\" aria-current=\"page\""));
        assert!(html.contains("href=\"/me/settings\" aria-current=\"page\""));
    }
}
