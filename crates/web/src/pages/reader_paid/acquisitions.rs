//! S034/S035: list only the pinned editions authorized by commerce.
use crate::pages::{escape_html, library};
use axum::response::Html;
use std::fmt::Write;
use tor_commerce::services::reader_views::{EditionOffer, ReadablePurchasesPage};

pub fn purchased_chapters_page(page: &ReadablePurchasesPage) -> Html<String> {
    purchased_chapters_page_with_reader(page, true)
}

pub fn purchased_chapters_page_with_reader(
    page: &ReadablePurchasesPage,
    reader_available: bool,
) -> Html<String> {
    render(page, reader_available, &[], "")
}

pub(crate) fn purchases_with_offers(
    page: &ReadablePurchasesPage,
    offers: &[EditionOffer],
    csrf: &str,
) -> Html<String> {
    render(page, true, offers, csrf)
}

pub(crate) fn edition_changed() -> Html<String> {
    library::secondary_page(
        "Глава не обновлена",
        "Условия изменились. Проверьте доступную редакцию ещё раз.",
        "purchases",
        r#"<a class="button" href="/me/purchases">Мои приобретения</a>"#,
        (
            true,
            crate::product_defaults::enabled("TOR_LAYER_PAGES_ENABLED"),
        ),
        None,
    )
}

fn render(
    page: &ReadablePurchasesPage,
    reader_available: bool,
    offers: &[EditionOffer],
    csrf: &str,
) -> Html<String> {
    let mut cards = String::new();
    if page.items.is_empty() {
        cards = library::empty_state(
            "Доступных глав пока нет",
            "Здесь появятся приобретённые главы, которые вы можете читать.",
            "/catalog",
            "Найти книгу",
        );
    }
    for item in &page.items {
        let book = escape_html(&item.book_title);
        let chapter = escape_html(&item.chapter_title);
        let purchase = item.purchase_id;
        let chapter_id = item.chapter_id;
        let mut update = String::new();
        if let Some(offer) = offers.iter().find(|offer| {
            offer.purchase_id == purchase && offer.previous_version_id == item.version_id
        }) {
            write!(
                update,
                r#"<details class="paid-library__update">
                    <summary>Есть новая версия · редакция {number}</summary>
                    <p>Глава откроется с начала. Вернуться к прежней редакции нельзя.</p>
                    <form method="post" action="/me/purchases/upgrade">
                      <input type="hidden" name="csrf_token" value="{token}">
                      <input type="hidden" name="purchase_id" value="{purchase}">
                      <input type="hidden" name="chapter_id" value="{chapter_id}">
                      <input type="hidden" name="previous_version_id" value="{previous}">
                      <input type="hidden" name="offered_version_id" value="{version}">
                      <button class="button" type="submit">Обновить бесплатно</button>
                    </form>
                   </details>"#,
                number = offer.version_no,
                token = escape_html(csrf),
                previous = item.version_id,
                version = offer.version_id,
            )
            .expect("write edition confirmation");
        }
        let action = if reader_available {
            format!(
                r#"<a class="button" href="/read/paid/{chapter_id}?purchase_id={purchase}"
                   aria-label="Читать купленную редакцию" aria-describedby="edition-{purchase}">Читать</a>"#
            )
        } else {
            r#"<span class="library-status library-status--muted paid-library__unavailable">Чтение временно недоступно</span>"#.to_owned()
        };
        write!(
            cards,
            r#"<article class="library-reading-card paid-library__item" data-chapter-id="{chapter_id}" data-purchase-id="{purchase}">
               <div class="library-reading-card__copy" id="edition-{purchase}">
                 <span class="library-status">Редакция {version_no}</span>
                 <h2>{book}</h2><p>Глава {chapter_no}. {chapter}</p>{update}
               </div>{action}</article>"#,
            version_no = item.version_no,
            chapter_no = item.chapter_no,
        )
        .expect("write purchased library card");
    }
    let next = page.next_after.map_or_else(String::new, |cursor| {
        format!(
            r#"<nav class="chapter-toc__more" aria-label="Страницы приобретений">
               <a class="button" rel="next" href="/me/purchases?after={cursor}">Следующие главы</a></nav>"#
        )
    });
    let hint = if reader_available && !page.items.is_empty() {
        r#"<div class="library-pane-head"><p>Главы открываются в выбранной редакции. Новые версии не заменяют её автоматически.</p></div>"#
    } else {
        ""
    };
    let body = if page.items.is_empty() {
        format!("{cards}{next}")
    } else {
        format!(r#"{hint}<div class="library-reading-list">{cards}</div>{next}"#)
    };
    library::secondary_page(
        "Мои приобретения",
        "Главы и редакции, доступные вам после покупки.",
        "purchases",
        &body,
        (
            true,
            crate::product_defaults::enabled("TOR_LAYER_PAGES_ENABLED"),
        ),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_library_links_to_exact_purchased_edition_and_escapes_titles() {
        use tor_commerce::services::reader_views::ReadablePurchase;
        let page = ReadablePurchasesPage {
            items: vec![ReadablePurchase {
                book_id: 7,
                purchase_id: 31,
                chapter_id: 23,
                version_id: 40,
                version_no: 1,
                chapter_no: 2,
                book_title: "Книга <script>опасно</script>".to_owned(),
                chapter_title: "Глава \"вторая\"".to_owned(),
            }],
            next_after: Some(31),
        };
        let html = purchased_chapters_page(&page).0;
        assert!(html.contains("<h1>Мои приобретения</h1>"));
        assert!(html.contains("class=\"section library-v2 paid-library\""));
        assert!(html.contains("library-account-back\" href=\"/me\""));
        assert!(html.contains("href=\"/me/purchases\" aria-current=\"page\""));
        assert!(html.contains("href=\"/library/shared\""));
        assert!(!html.contains("<!--LIBRARY_NAV_COUNT:"));
        assert!(html.contains("aria-describedby=\"edition-31\""));
        assert!(html.contains("id=\"edition-31\""));
        assert!(html.contains("href=\"/read/paid/23?purchase_id=31\""));
        assert!(html.contains("href=\"/me/purchases?after=31\""));
        assert!(html.contains("&lt;script&gt;опасно&lt;/script&gt;"));
        assert!(html.contains("&quot;вторая&quot;"));
        assert!(!html.contains("<script>опасно</script>"));
        assert!(!html.contains("dek_b64u"));
        assert!(!html.contains("ciphertext_url"));

        assert!(!html.contains("/me/purchases/upgrade"));
        let mut offer = EditionOffer {
            purchase_id: 31,
            previous_version_id: 40,
            version_id: 42,
            version_no: 2,
        };
        let offered = purchases_with_offers(&page, &[offer], "a&b").0;
        assert!(offered.contains("Есть новая версия · редакция 2"));
        assert!(offered.contains("Обновить бесплатно"));
        assert!(offered.contains(r#"name="csrf_token" value="a&amp;b""#));
        assert!(offered.contains(r#"name="offered_version_id" value="42""#));
        assert!(offered.contains(r#"href="/read/paid/23?purchase_id=31""#));
        offer.previous_version_id = 39;
        assert!(!purchases_with_offers(&page, &[offer], "csrf")
            .0
            .contains("/me/purchases/upgrade"));

        let checkout_only = purchased_chapters_page_with_reader(&page, false).0;
        assert!(checkout_only.contains("data-chapter-id=\"23\" data-purchase-id=\"31\""));
        assert!(checkout_only.contains("Чтение временно недоступно"));
        assert!(!checkout_only.contains("Главы открываются"));
        assert!(!checkout_only.contains("href=\"/read/paid/23?purchase_id=31\""));
        assert!(!checkout_only.contains("ciphertext_url"));
    }

    #[test]
    fn empty_page_offers_discovery_without_reader_or_payment_links() {
        let page = ReadablePurchasesPage {
            items: vec![],
            next_after: None,
        };
        let html = purchased_chapters_page(&page).0;
        assert!(html.contains("Доступных глав пока нет"));
        assert!(!html.contains("Главы открываются"));
        assert!(html.contains("href=\"/catalog\""));
        assert!(!html.contains("/read/paid/"));
        assert!(!html.contains("/me/purchases?after="));
        assert!(!html.contains("data-purchase-id="));
    }
}
