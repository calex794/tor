//! ADMIN-REDESIGN: presentation for already authorized queue items.
//! This module does not decide eligibility or construct an actor.
use super::super::escape_html;

pub(crate) enum QueueDecision {
    Registration { book: i64, revision: i64 },
    Cover { review: i64, revision: i64 },
    Deletion { book: i64, revision: i64 },
}

impl QueueDecision {
    fn fields(&self) -> (String, &'static str, i64, &'static str) {
        match *self {
            Self::Registration { book, revision } => (
                format!("/moderation/books/{book}/registration"),
                "expected_revision",
                revision,
                "action",
            ),
            Self::Cover { review, revision } => (
                format!("/moderation/covers/{review}/decision"),
                "expected_slot_revision",
                revision,
                "action",
            ),
            Self::Deletion { book, revision } => (
                format!("/moderation/books/{book}/deletion"),
                "request_revision",
                revision,
                "decision",
            ),
        }
    }

    fn reason_id(&self) -> String {
        match *self {
            Self::Registration { book, .. } => format!("admin-registration-reason-{book}"),
            Self::Cover { review, .. } => format!("admin-cover-reason-{review}"),
            Self::Deletion { book, .. } => format!("admin-deletion-reason-{book}"),
        }
    }

    fn actions(&self, csrf: &str) -> String {
        let (endpoint, field, revision, action) = self.fields();
        let token = escape_html(csrf);
        let reason_id = self.reason_id();
        let hidden = format!(
            r#"<input type="hidden" name="csrf_token" value="{token}"><input type="hidden" name="{field}" value="{revision}">"#
        );
        let explicit = matches!(self, Self::Deletion { .. });
        let confirmation = if explicit {
            r#"<label class="admin-queue-card__check"><input type="checkbox" name="confirmed" value="yes" required> Подтверждаю решение по этой заявке</label>"#
        } else {
            r#"<input type="hidden" name="confirmed" value="yes">"#
        };
        let approve = if explicit {
            format!(
                r#"<details class="admin-queue-card__decision admin-queue-card__approve"><summary class="ui-button"><span class="admin-queue-card__closed">Одобрить</span><span class="admin-queue-card__opened">Отмена</span></summary>
                <form method="post" action="{endpoint}" class="admin-form">{hidden}
                <p>Книга будет удалена из публичного каталога. Купленные и сохранённые главы останутся доступны по действующим правам.</p>
                {confirmation}<button class="ui-button" type="submit" name="{action}" value="approve">Подтвердить удаление</button></form></details>"#
            )
        } else {
            format!(
                r#"<form method="post" action="{endpoint}" class="admin-queue-card__approve">{hidden}{confirmation}<button class="ui-button" type="submit" name="{action}" value="approve">Одобрить</button></form>"#
            )
        };
        format!(
            r#"{approve}<details class="admin-queue-card__decision admin-queue-card__reject"><summary class="ui-button ui-button--ghost"><span class="admin-queue-card__closed">Отклонить</span><span class="admin-queue-card__opened">Отмена</span></summary>
            <form method="post" action="{endpoint}" class="admin-form">{hidden}{confirmation}
            <label for="{reason_id}">Причина отказа (обязательна)</label>
            <textarea class="ui-textarea" id="{reason_id}" name="reason" maxlength="2000" rows="2" required></textarea>
            <button class="ui-button ui-button--ghost" type="submit" name="{action}" value="reject">Подтвердить отказ</button></form></details>"#
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct QueueCardMetadata<'a> {
    pub actor_id: Option<i64>,
    pub actor_exists: bool,
    pub actor_label: Option<&'a str>,
    pub access_level: Option<&'a str>,
    pub waiting_seconds: i64,
}

/// Render only verified metadata; a missing projection is not a deleted account.
pub(crate) fn metadata(
    info: Option<QueueCardMetadata<'_>>,
    actor_id: Option<i64>,
    actor_role: &str,
) -> String {
    let info = info.filter(|value| value.actor_id == actor_id);
    let actor = identity_link(
        actor_id,
        info.map(|value| (value.actor_exists, value.actor_label)),
    );
    let (age, waiting) = match info {
        Some(value) => (
            age_label(value.access_level),
            waiting_text(value.waiting_seconds),
        ),
        None => ("Нет данных", "Нет данных".to_owned()),
    };
    let role = escape_html(actor_role);
    format!(
        r#"<p>{role}: {actor}</p><p class="admin-queue-card__metadata">Возраст: {age} · Ожидание: {waiting}</p>"#
    )
}

/// A verified account projection distinguishes missing rows from unknown data.
pub(crate) fn identity_link(id: Option<i64>, identity: Option<(bool, Option<&str>)>) -> String {
    match (id, identity) {
        (Some(id), Some((true, label))) => {
            let name = escape_html(label.unwrap_or("Пользователь"));
            format!(r#"<a href="/odmen/users?q={id}">{name} (#{id})</a>"#)
        }
        (Some(id), Some((false, _))) => format!("Удалённый пользователь (#{id})"),
        (Some(id), None) => format!("Пользователь (#{id})"),
        (None, _) => "Не указан".to_owned(),
    }
}

pub(crate) fn age_label(level: Option<&str>) -> &'static str {
    match level {
        Some("basic") => "Без ограничений",
        Some("adult") => "18+",
        Some("pro_adult") => "21+",
        None | Some("legacy") => "Не указан",
        Some(_) => "Неизвестно",
    }
}

pub(crate) fn waiting_text(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    if minutes == 0 {
        "Менее минуты".to_owned()
    } else if minutes < 60 {
        format!("{minutes} мин.")
    } else if minutes < 1440 {
        format!("{} ч. {} мин.", minutes / 60, minutes % 60)
    } else {
        format!("{} д. {} ч.", minutes / 1440, minutes % 1440 / 60)
    }
}

/// Render a same-origin preview, or an explicit unavailable state.
pub(crate) fn cover_preview(src: Option<&str>, label: &str) -> String {
    let label = escape_html(label);
    match src {
        Some(src) => {
            let src = escape_html(src);
            format!(
                r#"<details class="admin-queue-card__cover"><summary><img src="{src}" width="80" height="120" loading="lazy" alt="{label}"><span>{label}</span></summary></details>"#
            )
        }
        None => format!(
            r#"<div class="admin-queue-card__cover admin-queue-card__cover--unavailable"><div class="registration-cover--empty">Недоступна</div><span>{label}</span></div>"#
        ),
    }
}

/// Body is escaped server-rendered HTML supplied by the existing queue renderer.
/// CSRF is raw; it is escaped exactly once here. No client-supplied role or route.
pub(crate) fn render(body: &str, decision: Option<QueueDecision>, csrf: &str) -> String {
    let actions = decision.map_or_else(String::new, |value| value.actions(csrf));
    let state = if actions.is_empty() {
        " admin-queue-card--readonly"
    } else {
        ""
    };
    format!(
        r#"<article class="admin-record admin-queue-card{state}"><div class="admin-queue-card__body">{body}</div>{actions}</article>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_and_cover_keep_existing_post_contracts() {
        for (decision, route, revision) in [
            (
                QueueDecision::Registration {
                    book: 12,
                    revision: 3,
                },
                "/moderation/books/12/registration",
                "expected_revision",
            ),
            (
                QueueDecision::Cover {
                    review: 19,
                    revision: 3,
                },
                "/moderation/covers/19/decision",
                "expected_slot_revision",
            ),
        ] {
            let html = render("<h2>Fixture</h2>", Some(decision), "<&");
            assert_eq!(
                html.matches(&format!(r#"method="post" action="{route}""#))
                    .count(),
                2
            );
            assert_eq!(
                html.matches(&format!(r#"name="{revision}" value="3""#))
                    .count(),
                2
            );
            assert_eq!(
                html.matches(r#"name="csrf_token" value="&lt;&amp;""#)
                    .count(),
                2
            );
            assert_eq!(html.matches(r#"name="confirmed" value="yes""#).count(), 2);
            assert!(html.contains(r#"name="action" value="approve""#));
            assert!(html.contains(r#"name="action" value="reject""#));
            assert!(html.contains(r#"name="reason" maxlength="2000" rows="2" required"#));
            assert!(!html.contains("<script"));
        }
    }

    #[test]
    fn deletion_has_two_explicit_confirmation_forms() {
        let html = render(
            "<h2>Fixture</h2>",
            Some(QueueDecision::Deletion {
                book: 12,
                revision: 7,
            }),
            "token",
        );
        assert_eq!(
            html.matches(r#"type="checkbox" name="confirmed" value="yes" required"#)
                .count(),
            2
        );
        assert_eq!(
            html.matches(r#"name="request_revision" value="7""#)
                .count(),
            2
        );
        assert!(html.contains(r#"name="decision" value="approve""#));
        assert!(html.contains(r#"name="decision" value="reject""#));
        assert!(html.contains("Книга будет удалена из публичного каталога"));
    }

    #[test]
    fn readonly_card_cannot_submit() {
        let html = render("Нет полномочий", None, "secret");
        assert!(html.contains("admin-queue-card--readonly"));
        assert!(!html.contains("<form"));
        assert!(!html.contains("secret"));
    }

    #[test]
    fn metadata_distinguishes_unknown_and_deleted_and_escapes_nicknames() {
        let mut info = QueueCardMetadata {
            actor_id: Some(19),
            actor_exists: true,
            actor_label: Some("<script>nick</script>"),
            access_level: Some("adult"),
            waiting_seconds: 90_061,
        };
        let html = metadata(Some(info), Some(19), "Владелец");
        assert!(html.contains("/odmen/users?q=19"));
        assert!(html.contains("&lt;script&gt;nick&lt;/script&gt; (#19)"));
        assert!(html.contains("18+"));
        assert!(html.contains("1 д. 1 ч."));
        assert!(!html.contains("<script>"));
        let missing = metadata(None, Some(19), "Владелец");
        assert!(missing.contains("Нет данных"));
        assert!(!missing.contains("Удалённый"));
        assert!(!metadata(Some(info), Some(20), "Владелец").contains("nick"));
        info.actor_exists = false;
        assert!(
            metadata(Some(info), Some(19), "Владелец").contains("Удалённый пользователь (#19)")
        );
    }

}
