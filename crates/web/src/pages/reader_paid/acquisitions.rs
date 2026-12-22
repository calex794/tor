//! S034/S035: list only the pinned editions authorized by commerce.
use crate::pages::{escape_html, layout};
use axum::response::Html;
use std::fmt::Write;
use tor_commerce::services::reader_views::ReadablePurchasesPage;

pub fn purchased_chapters_page(page: &ReadablePurchasesPage) -> Html<String> {
    purchased_chapters_page_with_reader(page, true)
}

pub fn purchased_chapters_page_with_reader(
    page: &ReadablePurchasesPage,
    reader_available: bool,
) -> Html<String> {
    let mut cards = String::new();
    if page.items.is_empty() {
        cards.push_str(
            r#"<div class="library-placeholder">
               <h2>Доступных глав пока нет</h2>
               <p>Здесь появятся приобретённые главы, которые вы можете читать.</p>
               <a class="button" href="/catalog">Найти книгу</a>
               </div>"#,
        );
    }
    for item in &page.items {
        let book = escape_html(&item.book_title);
        let chapter = escape_html(&item.chapter_title);
        let purchase = item.purchase_id;
        let chapter_id = item.chapter_id;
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
                 <h2>{book}</h2><p>Глава {chapter_no}. {chapter}</p>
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
        r#"<div class="library-pane-head"><p>Главы открываются в той редакции, которую вы приобрели.</p></div>"#
    } else {
        ""
    };
    let body = format!(
        r#"<section class="section library-v2 paid-library"><div class="container library-shell">
           <nav class="breadcrumbs" aria-label="Навигационная цепочка">
             <a href="/me">Мой кабинет</a><span aria-hidden="true">/</span>
             <a href="/me/library">Библиотека</a><span aria-hidden="true">/</span>
             <span aria-current="page">Приобретения</span>
           </nav>
           <div class="library-topline"><h1>Мои приобретения</h1></div>
           {hint}
           <div class="library-reading-list">{cards}</div>{next}
           </div></section>"#
    );
    layout(
        "Мои приобретения",
        "Главы и редакции, доступные вам после покупки.",
        &body,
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
        assert!(html.contains("aria-describedby=\"edition-31\""));
        assert!(html.contains("id=\"edition-31\""));
        assert!(html.contains("href=\"/read/paid/23?purchase_id=31\""));
        assert!(html.contains("href=\"/me/purchases?after=31\""));
        assert!(html.contains("&lt;script&gt;опасно&lt;/script&gt;"));
        assert!(html.contains("&quot;вторая&quot;"));
        assert!(!html.contains("<script>опасно</script>"));
        assert!(!html.contains("dek_b64u"));
        assert!(!html.contains("ciphertext_url"));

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
