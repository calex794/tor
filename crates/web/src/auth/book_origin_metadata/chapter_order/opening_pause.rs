//! The private group-actions page explains, but never changes, an opening.
use super::{session_token_digest, AuthState, AuthorError, HeaderMap};
use tor_books::repositories::postgres::PaidOpeningDraftPause;

pub(super) async fn panel(
    state: &AuthState,
    headers: &HeaderMap,
    book: i64,
) -> Result<String, AuthorError> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(AuthorError::Forbidden)?;
    let pause = match state
        .authoring
        .owned_paid_opening_draft_pause(&session_token_digest(&token), book)
        .await
    {
        Ok(pause) => pause,
        Err(AuthorError::Unavailable) => {
            return Ok("<p>Не удалось проверить автооткрытие. Обновите страницу позже.</p>".into())
        }
        Err(err) => return Err(err),
    };
    Ok(pause.map_or_else(String::new, |pause| {
        render(book, pause, state.paid_author_available)
    }))
}

fn render(book: i64, pause: PaidOpeningDraftPause, editor_available: bool) -> String {
    let editor = if editor_available {
        let chapter = pause.chapter_id;
        format!(
            r#"<p><a href="/me/books/{book}/chapters/{chapter}/edit">Открыть редактор главы</a></p>"#
        )
    } else {
        String::new()
    };
    let number = pause.chapter_no;
    format!(
        r#"<section id="paid-opening-draft-pause" class="author-editor__panel">
<h2>Автооткрытие на паузе</h2>
<p>У главы №{number} есть рабочий черновик. Глава пока не стала бесплатной, лимит не потрачен.</p>
{editor}</section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_editor_link_only_when_available() {
        let pause = PaidOpeningDraftPause {
            chapter_id: 47,
            chapter_no: 12,
            target_unix: 1_767_225_600,
        };
        let html = render(33, pause, true);
        assert!(html.contains("главы №12"));
        assert!(html.contains("/me/books/33/chapters/47/edit"));
        assert!(!html.contains("<form"));
        assert!(!render(33, pause, false).contains("/edit"));
    }
}
