//! HOME-V10 rank sidebar. Only the selected period is hydrated and rendered.
use crate::pages::{self, PublicBookCard};
use std::collections::HashSet;
use std::fmt::Write;
use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};
use tor_search::repositories::showcases::HomeRankPeriod;

pub(super) const MARKER: &str = "<!--HOME_RANK_PANEL-->";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Period {
    Day,
    #[default]
    Week,
    Month,
    History,
}

impl Period {
    const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::History];

    pub(super) fn from_query(query: Option<&str>) -> Self {
        query
            .unwrap_or_default()
            .split('&')
            .find_map(|part| match part {
                "rank=day" => Some(Self::Day),
                "rank=week" => Some(Self::Week),
                "rank=month" => Some(Self::Month),
                "rank=all" => Some(Self::History),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub(super) fn rank(self) -> HomeRankPeriod {
        match self {
            Self::Day => HomeRankPeriod::Day,
            Self::Week => HomeRankPeriod::Week,
            Self::Month => HomeRankPeriod::Month,
            Self::History => HomeRankPeriod::RetainedHistory,
        }
    }

    fn labels(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Day => ("day", "День", "Топ дня"),
            Self::Week => ("week", "Неделя", "Топ недели"),
            Self::Month => ("month", "Месяц", "Топ месяца"),
            // History coverage is not yet attested as site lifetime.
            Self::History => ("all", "История", "Топ за историю учёта"),
        }
    }
}

pub(super) type RankedCards = Vec<(PublicBookCard, u64)>;

pub(super) fn render(
    period: Period,
    rows: &[(PublicBookCard, u64)],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
    ready: bool,
) -> String {
    if !ready {
        return String::new();
    }
    let (_, _, heading) = period.labels();
    let mut html = format!(
        r#"<section id="home-rank" class="home-v10-rank" aria-labelledby="home-rank-title"><h2 id="home-rank-title">{heading}</h2><nav class="home-v10-rank-periods" aria-label="Период рейтинга">"#
    );
    for option in Period::ALL {
        let (key, label, _) = option.labels();
        let selected = if period == option {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            html,
            r#"<a href="/?rank={key}#home-rank"{selected}>{label}</a>"#
        )
        .expect("write rank link");
    }
    html.push_str("</nav>");
    if rows.is_empty() {
        html.push_str(
            r#"<p class="home-v10-rank-empty">Нет доступных книг за этот период.</p></section>"#,
        );
        return html;
    }
    html.push_str(r#"<ol class="home-v10-rank-list">"#);
    for (book, score) in rows.iter().take(5) {
        let Ok(id) = i64::try_from(book.id) else {
            continue;
        };
        let title = pages::escape_html(&book.title);
        let cover = pages::book_card_parts::mini_home_cover(book.id, covers.contains(&book.id));
        let observation = crate::flow_exposure::attributes(
            issuer,
            CardObservation {
                book_id: id,
                surface: ExposureSurface::Home,
                editorial: None,
            },
        );
        write!(
            html,
            r#"<li{observation}><a data-flow-link href="/books/{id}">{cover}<span class="home-v10-rank-copy"><strong>{title}</strong><small>{score} · подтверждённые читатели</small></span></a></li>"#
        )
        .expect("write rank card");
    }
    html.push_str("</ol></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_period_is_allowlisted_and_html_is_escaped() {
        assert_eq!(Period::from_query(None), Period::Week);
        assert_eq!(Period::from_query(Some("x=1&rank=month")), Period::Month);
        assert_eq!(Period::from_query(Some("rank=<script>")), Period::Week);
        let book = PublicBookCard {
            id: 21,
            title: "<unsafe>".into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        };
        let html = render(
            Period::Month,
            &[(book, 12)],
            &HashSet::from([21]),
            None,
            true,
        );
        assert!(html.contains("Топ месяца"));
        assert!(html.contains(r#"href="/?rank=month#home-rank" aria-current="page""#));
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(html.contains("/covers/21/card.webp"));
        assert_eq!(html.matches("aria-current=").count(), 1);
        assert!(render(Period::Day, &[], &HashSet::new(), None, false).is_empty());
        let empty = render(Period::Day, &[], &HashSet::new(), None, true);
        assert!(empty.contains("Нет доступных книг"));
        assert!(empty.contains("/?rank=month#home-rank"));
    }
}
