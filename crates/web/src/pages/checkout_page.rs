//! S034: deliberate, non-JavaScript internal-wallet confirmation for a single chapter.
use super::{escape_html, layout};
use axum::response::Html;
use tor_commerce::repositories::checkout::PublishedChapterOffer;

pub fn chapter_purchase_form(
    offer: &PublishedChapterOffer,
    csrf: &str,
    command_key: &str,
) -> Html<String> {
    let book = escape_html(&offer.book_title);
    let chapter = escape_html(&offer.chapter_title);
    let price = crate::pc_amount::amount(offer.price_minor);
    let body = format!(
        r#"<section class="section auth-section">
  <div class="container">
    <div class="auth-card reader-access-page">
      <p class="eyebrow">Подтверждение покупки</p>
      <h1>Купить главу</h1>
      <p class="purchase-book"><strong>{book}</strong><br>Глава {chapter_no}. {chapter}</p>
      <p class="purchase-amount"><span>К списанию из кошелька</span> <strong class="purchase-price">{price} PC</strong></p>
      <p>Вы приобретаете текущую редакцию главы. Она останется у вас после правок автора.</p>
      <form method="post" action="/me/chapters/{id}/buy">
        <input type="hidden" name="expected_version_id" value="{version}">
        <input type="hidden" name="expected_price_minor" value="{minor}">
        <input type="hidden" name="command_key" value="{key}">
        <input type="hidden" name="csrf_token" value="{csrf}">
        <div class="purchase-actions">
          <button class="button" type="submit"><span>Подтвердить покупку за <span class="purchase-price">{price} PC</span></span></button>
          <a class="button button--quiet" href="/reader/{id}">Отмена</a>
        </div>
      </form>
      <p class="purchase-note">Оплата только с внутреннего кошелька. Если связь прервётся, перед повторной оплатой проверьте раздел <a href="/me/purchases">Мои приобретения</a>.</p>
      <a href="/books/{book_id}#chapters">Вернуться к книге</a>
    </div>
  </div>
</section>"#,
        book = book,
        chapter_no = offer.chapter_no,
        chapter = chapter,
        price = price,
        id = offer.chapter_id,
        version = offer.version_id,
        minor = offer.price_minor,
        key = escape_html(command_key),
        csrf = escape_html(csrf),
        book_id = offer.book_id,
    );
    layout(
        "Подтверждение покупки",
        "Покупка одной опубликованной главы.",
        &body,
    )
}

/// A declined payment never claims that money was taken.
pub fn chapter_purchase_problem(chapter_id: i64, message: &str) -> Html<String> {
    let body = format!(
        r#"<section class="section auth-section">
  <div class="container"><div class="auth-card reader-access-page">
    <h1>Не удалось подтвердить покупку</h1>
    <p role="alert">{message}</p>
    <p>Если соединение прервалось после подтверждения, покупка могла сохраниться. Перед повторной оплатой проверьте раздел «Мои приобретения».</p>
    <a class="button" href="/me/purchases">Проверить приобретения</a>
    <a href="/me/chapters/{chapter_id}/buy">Открыть предложение заново</a>
  </div></div>
</section>"#,
        message = escape_html(message),
    );
    layout(
        "Проверка покупки",
        "Неизвестный результат операции следует сверить с сохранёнными правами.",
        &body,
    )
}

pub fn package_only_notice(
    book_id: i64,
    layer_id: i64,
    layer_title: &str,
    until_utc: Option<&str>,
) -> Html<String> {
    let title = escape_html(layer_title);
    let deadline = until_utc.map_or_else(
        || {
            "Прямая покупка новых платных глав недоступна, пока автор не изменит условия."
                .to_owned()
        },
        |until| {
            format!(
                "До {} UTC новые платные главы продаются только в пакете.",
                escape_html(until)
            )
        },
    );
    layout(
        "Глава доступна через пакет",
        "Способ приобретения платных глав.",
        &format!(
            "<section class=\"section auth-section\"><div class=\"container\"><div class=\"auth-card reader-access-page\">
             <h1>Доступно через пакет</h1><p>{deadline}</p>
             <p>Пакет: <strong>{title}</strong>. Проверьте состав, срок действия и цену до оплаты.</p>
             <a class=\"button\" href=\"/layers/{}\">Посмотреть пакет</a>
             <p><a href=\"/books/{book_id}#chapters\">Вернуться к книге</a> · <a href=\"/me/purchases\">Мои приобретения</a></p>
             </div></div></section>",
            layer_id
        ),
    )
}

#[cfg(test)]
mod package_notice_tests {
    use super::*;

    #[test]
    fn s034_unconfirmed_purchase_never_claims_funds_were_not_debited() {
        let html = chapter_purchase_problem(17, "Покупка временно недоступна.").0;
        assert!(html.contains("Не удалось подтвердить покупку"));
        assert!(html.contains("Проверить приобретения"));
        assert!(html.contains("href=\"/me/purchases\""));
        assert!(html.contains("href=\"/me/chapters/17/buy\""));
        assert!(!html.contains("Средства не списаны"));
        assert!(!html.contains("Покупка не выполнена"));
        assert!(!html.contains("name=\"command_key\""));
    }

    #[test]
    fn package_notice_escapes_title_and_exposes_only_public_destination() {
        let page =
            package_only_notice(41, 19, "<script>unsafe</script>", Some("22.11.2026 12:00")).0;
        assert!(page.contains("Доступно через пакет"));
        assert!(page.contains("href=\"/layers/19\""));
        assert!(page.contains("href=\"/books/41#chapters\""));
        assert!(page.contains("&lt;script&gt;unsafe&lt;/script&gt;"));
        assert!(!page.contains("<script>unsafe</script>"));
        assert!(page.contains("22.11.2026 12:00 UTC"));
        assert!(!page.contains("name=\"expected_price_minor\""));
    }
}
