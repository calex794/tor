//! Private administrator view of a cover review; the POST handler is unchanged.
use crate::pages;
use pages::admin_shell::queue_card::{self, QueueDecision};
use tor_accounts::repositories::moderation_card_info::ModerationCardInfo;
use tor_books::repositories::cover_review::PendingCoverReview;

pub(super) fn render(
    item: &PendingCoverReview,
    info: Option<&ModerationCardInfo>,
    csrf: &str,
    preview_available: bool,
) -> String {
    let title = pages::escape_html(&item.title);
    let label = if item.expected_slot_revision == 0 {
        "Первая обложка"
    } else {
        "Замена обложки"
    };
    let images = if item.can_review {
        let candidate = format!("/moderation/covers/{}/preview", item.id);
        let new = queue_card::cover_preview(
            preview_available.then_some(candidate.as_str()),
            "Новая обложка",
        );
        let current = if item.expected_slot_revision > 0 {
            let src = info
                .filter(|value| {
                    preview_available
                        && value.actor_id == Some(item.submitted_by_user_id)
                        && value.approved_cover_revision == Some(item.expected_slot_revision)
                })
                .map(|_| {
                    format!(
                        "/odmen/moderation/cover-preview/replacement/{}/{}/{}",
                        item.id, item.expected_slot_revision, item.expected_slot_revision
                    )
                });
            queue_card::cover_preview(src.as_deref(), "Текущая обложка")
        } else {
            String::new()
        };
        format!(r#"<div class="admin-queue-card__cover-pair">{current}{new}</div>"#)
    } else {
        String::new()
    };
    let note = if item.can_review {
        ""
    } else {
        "<p>Заявку должен рассмотреть другой модератор.</p>"
    };
    let meta = queue_card::metadata(
        info.map(Into::into),
        Some(item.submitted_by_user_id),
        "Загрузил",
    );
    let body = format!(
        r#"<div class="admin-queue-card__media">{images}<div><h2><a href="/books/{book}">{title}</a></h2>
        <p>Книга #{book} · {label} · Кандидат #{review}</p>{meta}
        <p><a href="/moderation/books/{book}/cover-history">История обложек</a> · <a href="/moderation/books/{book}/history">История книги</a></p>{note}</div></div>"#,
        book = item.book_id,
        review = item.id,
    );
    queue_card::render(
        &body,
        item.can_review.then_some(QueueDecision::Cover {
            review: item.id,
            revision: item.expected_slot_revision,
        }),
        csrf,
    )
}
