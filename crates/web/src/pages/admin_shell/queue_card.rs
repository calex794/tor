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
}
