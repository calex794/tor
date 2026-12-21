//! Script-free public feedback on the package, separate from checkout.
use crate::pages::escape_html;
use std::fmt::Write;
use tor_commerce::repositories::layer_feedback::LayerFeedback;

pub(super) fn section(
    layer: i64,
    row: &LayerFeedback,
    csrf: Option<&str>,
    request_key: &str,
) -> String {
    let mut html = String::from(
        r#"<section class="layer-panel layer-feedback" id="layer-feedback" aria-labelledby="layer-feedback-title"><h2 id="layer-feedback-title">Оценки и комментарии пакета</h2>"#,
    );
    if let Some(average) = row.average_rating.filter(|_| row.rating_count > 0) {
        write!(
            html,
            r#"<p class="layer-feedback__rating"><strong aria-label="Оценка пакета {average:.2} из 5">★ {average:.2}</strong><span>Оценок: {}</span></p>"#,
            row.rating_count
        )
        .expect("String");
    } else {
        html.push_str("<p>Оценок пока нет</p>");
    }
    let writable = csrf.filter(|_| row.can_post && !request_key.is_empty());
    if let Some(csrf) = writable {
        let csrf = escape_html(csrf);
        write!(
            html,
            r#"<form class="layer-feedback__form" method="post" action="/layers/{layer}/feedback" aria-label="Оценить пакет"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="rate"><fieldset class="layer-feedback__stars"><legend>Ваша оценка</legend>"#
        )
        .expect("String");
        for score in 1..=5 {
            let checked = if row.viewer_rating == Some(score) {
                " checked"
            } else {
                ""
            };
            let stars = "★".repeat(score as usize);
            write!(
                html,
                r#"<label><input type="radio" name="score" value="{score}"{checked} required aria-label="{score} из 5"><span aria-hidden="true">{stars}</span></label>"#
            )
            .expect("String");
        }
        let key = escape_html(request_key);
        write!(
            html,
            r#"</fieldset><button type="submit" class="ui-button ui-button--primary">Сохранить оценку</button></form><form class="layer-feedback__form" method="post" action="/layers/{layer}/feedback" aria-label="Оставить комментарий"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="comment"><input type="hidden" name="request_key" value="{key}"><label for="layer-comment-body">Комментарий</label><textarea id="layer-comment-body" name="body" rows="4" maxlength="2000" required></textarea><button type="submit" class="ui-button ui-button--primary">Отправить комментарий</button></form>"#
        )
        .expect("String");
    } else {
        html.push_str(r#"<p class="layer-note"><a href="/login">Войдите</a>, чтобы оценить пакет или оставить комментарий.</p>"#);
    }
    if row.comments.is_empty() {
        html.push_str("<p>Комментариев пока нет</p>");
    }
    for comment in &row.comments {
        let author = escape_html(&comment.author_name);
        let body = escape_html(&comment.body);
        write!(
            html,
            r#"<article class="layer-feedback__comment" data-layer-comment="{}"><h3>{author}</h3><p>{body}</p>"#,
            comment.id
        )
        .expect("String");
        if let Some(csrf) = writable.filter(|_| comment.can_delete) {
            let csrf = escape_html(csrf);
            write!(
                html,
                r#"<form method="post" action="/layers/{layer}/feedback"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="delete"><input type="hidden" name="comment_id" value="{}"><button type="submit" class="ui-button ui-button--ghost">Удалить комментарий</button></form>"#,
                comment.id
            )
            .expect("String");
        }
        html.push_str("</article>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_commerce::repositories::layer_feedback::LayerComment;

    #[test]
    fn guest_and_actor_controls_are_scoped_and_escaped() {
        let row = LayerFeedback {
            rating_count: 2,
            average_rating: Some(3.5),
            viewer_rating: Some(4),
            can_post: true,
            comments: vec![LayerComment {
                id: 8,
                author_name: "<user>".into(),
                body: "<script>alert(1)</script>".into(),
                can_delete: true,
            }],
        };
        let html = section(7, &row, Some("csrf<&"), "key");
        assert!(html.contains("Оценка пакета 3.50 из 5"));
        assert!(html.contains("value=\"4\" checked"));
        assert!(html.contains("/layers/7/feedback"));
        assert!(html.contains("Удалить комментарий"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("csrf&lt;&amp;"));
        let guest = section(7, &row, None, "");
        assert!(!guest.contains("<form"));
        assert!(!guest.contains("Удалить комментарий"));
        assert!(guest.contains("Оценка пакета 3.50 из 5"));
    }
}
