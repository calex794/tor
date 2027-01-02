//! Canonical server-rendered security navigation; legacy URLs remain usable.
use std::fmt::Write;

const BASE: &str = "/odmen/security/traffic";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum View {
    Overview,
    Traffic,
    Bots,
    Geography,
    Bans,
    Errors,
    History,
    Diagnostics,
    LegacyVps,
    LegacyProcess,
}

const TABS: [(View, &str, &str); 8] = [
    (View::Overview, "overview", "Обзор"),
    (View::Traffic, "traffic", "Трафик"),
    (View::Bots, "bots", "Боты"),
    (View::Geography, "geography", "География"),
    (View::Bans, "bans", "Блокировки"),
    (View::Errors, "errors", "Ошибки"),
    (View::History, "history", "История"),
    (View::Diagnostics, "diagnostics", "Диагностика"),
];

impl View {
    pub(super) fn selected(query: &str) -> Self {
        let view = query.split('&').find_map(|p| p.strip_prefix("view="));
        match view {
            Some("vps") => Self::LegacyVps,
            Some("process") => Self::LegacyProcess,
            _ => TABS
                .iter()
                .find(|(_, key, _)| Some(*key) == view)
                .map_or(Self::Overview, |(tab, _, _)| *tab),
        }
    }

    fn active(self) -> Self {
        match self {
            Self::LegacyVps => Self::Overview,
            Self::LegacyProcess => Self::Diagnostics,
            other => other,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::LegacyVps => "vps",
            Self::LegacyProcess => "process",
            other => TABS
                .iter()
                .find(|(tab, _, _)| *tab == other)
                .map_or("overview", |(_, key, _)| *key),
        }
    }

    pub(super) fn heading(self) -> &'static str {
        match self {
            Self::Overview | Self::LegacyVps => "Безопасность: активность VPS",
            Self::Traffic => "Трафик VPS",
            Self::Bots => "Автоматизированный трафик",
            Self::Geography => "География и сети",
            Self::Diagnostics => "Диагностика VPS",
            Self::Bans => "Безопасность: блокировки Fail2ban",
            Self::Errors => "Ошибки страниц",
            Self::History => "Безопасность: история VPS",
            Self::LegacyProcess => "Безопасность: активность запросов",
        }
    }
}

pub(super) fn wrap(view: View, period: &str, body: &str) -> String {
    // All link values are fixed enum or allowlisted period values, never raw query text.
    let period = match period {
        "15min" | "hourly" | "daily" | "weekly" => period,
        _ => "daily",
    };
    let mut out = format!(
        "<section class=\"section\"><div class=\"container admin-traffic\" data-security-view=\"{}\"><h1>Безопасность TOR</h1><nav class=\"security-tabs\" aria-label=\"Разделы безопасности\">",
        view.active().key()
    );
    for (tab, key, label) in TABS {
        let current = if tab == view.active() {
            " aria-current=\"page\""
        } else {
            ""
        };
        let _ = write!(
            out,
            "<a href=\"{BASE}?view={key}&amp;period={period}\"{current}>{label}</a>"
        );
    }
    out.push_str("</nav>");
    out.push_str(body);
    out.push_str("</div></section>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_legacy_links_are_stable() {
        assert_eq!(View::selected(""), View::Overview);
        assert_eq!(View::selected("view=unknown"), View::Overview);
        assert_eq!(View::selected("view=vps"), View::LegacyVps);
        assert_eq!(View::selected("view=process"), View::LegacyProcess);
        assert_eq!(View::selected("view=bots&view=errors"), View::Bots);
        assert_eq!(View::selected("view=../secret"), View::Overview);
    }

    #[test]
    fn all_tabs_have_one_active_link_and_a_fixed_period() {
        for (tab, key, _) in TABS {
            let html = wrap(tab, "weekly", "content");
            assert!(html.contains(&format!("data-security-view=\"{key}\"")));
            assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
            assert_eq!(html.matches("&amp;period=weekly").count(), 8);
        }
        let html = wrap(View::Overview, "<script>", "");
        assert!(!html.contains("<script>"));
        assert_eq!(html.matches("&amp;period=daily").count(), 8);
    }
}
