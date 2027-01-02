//! Private administrator view of a cover review; the POST handler is unchanged.
use crate::pages;
use pages::admin_shell::queue_card::{self, QueueDecision};
use tor_accounts::repositories::moderation_card_info::ModerationCardInfo;
use tor_books::repositories::cover_review::PendingCoverReview;

pub(super) fn render(
    item: &PendingCoverReview,
    info: Option<&ModerationCardInfo>,
    csrf: &str,
) -> String {
    let title = pages::escape_html(&item.title);
    let label = if item.expected_slot_revision == 0 {
        "Первая обложка"
    } else {
        "Замена обложки"
    };
    let image = if item.can_review {
        format!(
            r#"<details class="admin-queue-card__cover"><summary><img src="/moderation/covers/{}/preview" width="80" height="120" loading="lazy" alt="Новая обложка"><span>Новая обложка</span></summary></details>"#,
            item.id,
        )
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
        r#"<div class="admin-queue-card__media">{image}<div><h2>{title}</h2>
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
