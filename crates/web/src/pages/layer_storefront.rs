//! S031: NEwBOO-inspired public Layer offer and private purchased-term pages.
//! All names are escaped; no plaintext paid chapter, S3 token or buyer ID.
mod feedback;
use super::{escape_html, layout, layout_with_seo, seo_head};
use axum::response::Html;
use std::fmt::Write;
use tor_commerce::{
    domain::layer_feedback::LayerFeedback,
    repositories::layer_storefront::{ArchivedLayerReader, LayerStorefront, LayerTermCard},
};
use tor_reading::services::library::shelf::LibraryNavigationCounts;

fn pc_price(minor: i64) -> String {
    format!("{} PC", crate::pc_amount::amount(minor))
}

fn kind_label(kind: &str) -> &'static str {
    if kind == "lifetime" {
        "Бессрочный доступ с будущими пополнениями"
    } else {
        "30 дней без автоматического продления"
    }
}

pub fn offer_page(
    offer: &LayerStorefront,
    viewer: Option<i64>,
    csrf: Option<&str>,
    key: Option<&str>,
    purchased: bool,
    checkout_enabled: bool,
    feedback: Option<(&LayerFeedback, &str)>,
) -> Html<String> {
    let title = escape_html(&offer.title);
    let package_cover = if let Some(book) = offer.selected_book_cover_id {
        format!(
            r#"<img src="/covers/{book}/card.webp" alt="Выбранная обложка книги из пакета" class="layer-cover__image" width="190" height="285">"#
        )
    } else if offer.has_package_cover {
        format!(
            r#"<img src="/layers/{}/cover/main.webp" alt="Обложка пакета" class="layer-cover__image" width="190" height="285">"#,
            offer.id
        )
    } else {
        String::new()
    };
    let mut list = String::new();
    if offer.public_books.is_empty() {
        list.push_str(
            "<div class=\"ui-empty-state\"><h2 class=\"ui-empty-state__title\">В пакете пока нет опубликованных книг</h2><p class=\"ui-empty-state__text\">Покупка пока недоступна.</p></div>",
        );
    } else {
        list.push_str("<div class=\"layer-storefront-books\">");
        for book in &offer.public_books {
            let book_title = escape_html(&book.title);
            let cover = if book.has_cover {
                format!(
                    "<img src=\"/covers/{}/card.webp\" alt=\"\" loading=\"lazy\" decoding=\"async\">",
                    book.id
                )
            } else {
                format!(
                    "<span>{}</span>",
                    escape_html(&book.title.chars().next().unwrap_or('К').to_string())
                )
            };
            write!(
                list,
                "<a class=\"layer-storefront-book\" href=\"/books/{}\"><span class=\"layer-storefront-book__cover\" aria-hidden=\"true\">{cover}</span><span class=\"layer-storefront-book__title\">{book_title}</span></a>",
                book.id
            )
            .expect("write book card");
        }
        list.push_str("</div>");
        if i64::try_from(offer.public_books.len())
            .is_ok_and(|count| offer.public_book_count > count)
        {
            list.push_str("<p class=\"layer-note\">Показаны первые 40 опубликованных книг.</p>");
        }
    }
    let price = pc_price(offer.price_minor);
    let kind = kind_label(&offer.term_kind);
    let price_card = format!(
        "<span class=\"layer-offer__label\">{kind}</span>
         <strong class=\"layer-offer__price\">{price}</strong>
         <span class=\"layer-offer__meta\">{} книг</span>",
        offer.public_book_count
    );
    // The original NEwBOO pricing card itself is the buy button/link.
    // Render the card once: never show two competing price blocks.
    let interactive_pricing = checkout_enabled
        && offer.public_book_count > 0
        && viewer != Some(offer.owner_id)
        && !offer.has_lifetime_access
        && (viewer.is_none() || (csrf.is_some() && key.is_some()));
    let static_price_card = if interactive_pricing {
        String::new()
    } else {
        format!(
            "<div class=\"layer-offer\"><div class=\"layer-offer__box\">{price_card}</div></div>"
        )
    };
    let mut action = String::new();
    if offer.public_book_count == 0 {
        action.push_str("<p class=\"layer-note\" role=\"status\">Оплата станет доступна после публикации книг.</p>");
    } else if viewer == Some(offer.owner_id) {
        action.push_str("<p class=\"layer-note\">Автор не покупает собственный пакет.</p>");
    } else if offer.has_lifetime_access {
        action.push_str("<p class=\"ui-alert ui-alert--success\" role=\"status\">Этот пакет уже доступен в вашем аккаунте.</p><a class=\"ui-button ui-button--primary\" href=\"/me/library/layers\">Мои пакеты</a>");
    } else if !checkout_enabled {
        action.push_str("<p class=\"layer-note\" role=\"status\">Покупка временно отключена. Уже оплаченные сроки сохраняются.</p>");
    } else if viewer.is_none() {
        write!(
            action,
            "<div class=\"layer-offer\"><a class=\"layer-offer__box layer-offer__box--button\" href=\"/login\">{price_card}
             <span class=\"layer-offer__meta\">Войти и подписаться</span></a></div>"
        )
        .expect("String");
    } else if let (Some(csrf), Some(key)) = (csrf, key) {
        let button = if offer.has_access && offer.term_kind == "lifetime" {
            "Подписаться бессрочно"
        } else if offer.has_access {
            "Продлить ещё на 30 дней"
        } else {
            "Подписаться"
        };
        write!(
            action,
            "<form method=\"post\" action=\"/layers/{}/purchase\" class=\"layer-purchase-form\">
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">
             <input type=\"hidden\" name=\"idempotency_key\" value=\"{}\">
             <input type=\"hidden\" name=\"expected_offer_id\" value=\"{}\">
             <input type=\"hidden\" name=\"expected_version_id\" value=\"{}\">
             <input type=\"hidden\" name=\"expected_price_minor\" value=\"{}\">
             <label class=\"layer-purchase-confirm\"><input type=\"checkbox\" name=\"confirm\" value=\"1\" required>
             <span>Подтверждаю разовую покупку за {price}. {kind}. Автосписаний нет.</span></label>
             <div class=\"layer-offer\"><button type=\"submit\" class=\"layer-offer__box layer-offer__box--button\">
               {price_card}
               <span class=\"layer-offer__meta\">{button}</span>
             </button></div></form>",
            offer.id,
            escape_html(csrf),
            escape_html(key),
            offer.offer_id,
            offer.version_id,
            offer.price_minor
        )
        .expect("write purchase form");
    } else {
        action.push_str("<p class=\"layer-note\" role=\"status\">Покупка сейчас отключена. Уже оплаченный доступ сохраняется.</p>");
    }
    let lifetime_notice = if offer.term_kind == "lifetime" {
        "<p class=\"layer-note\"><strong>Бессрочная покупка:</strong> право чтения распространяется и на будущие книги, добавленные в пакет. Изменение текущего состава не отменяет ранее полученные права.</p>"
    } else {
        ""
    };
    let notice = if purchased && offer.has_access {
        "<p class=\"ui-alert ui-alert--success\" role=\"status\">Доступ к пакету сейчас действует. Его срок указан в личной библиотеке.</p>"
    } else {
        ""
    };
    let package_cover = if package_cover.is_empty() {
        r#"<div class="layer-cover__placeholder" aria-hidden="true">Пакет</div>"#.to_owned()
    } else {
        package_cover
    };
    let feedback_html = feedback.map_or_else(String::new, |(row, key)| {
        feedback::section(offer.id, row, csrf, key)
    });
    let content = format!(
        "<section class=\"layers-page tor-public-surface\"><div class=\"container\">
         <header class=\"ui-page-header ui-page-header--stackable tor-package-hero\"><div class=\"tor-package-hero__cover\">{package_cover}</div><div class=\"ui-page-header__content\"><p class=\"ui-page-header__kicker\">Пакет доступа</p>
         <h1 class=\"ui-page-header__title\">{title}</h1>
         <p class=\"ui-page-header__text\">Книги автора в одном пакете. Условия доступа указаны до оплаты.</p></div>
         <a class=\"ui-button ui-button--ghost\" href=\"#layer-purchase\">К условиям покупки</a></header>
         {notice}
         <div class=\"layers-public-layout\">
           <section class=\"layer-panel\" aria-labelledby=\"layer-books-title\">
             <h2 id=\"layer-books-title\">Состав пакета</h2>
             <p class=\"layer-note\">Опубликованных книг: {}. Состав может пополняться по правилам выбранного доступа.</p>
             {list}
           </section>
           <aside id=\"layer-purchase\" tabindex=\"-1\" class=\"layer-panel layer-storefront-offer\" aria-label=\"Условия покупки\">
             {static_price_card}
             {action}
             {lifetime_notice}
             <p class=\"layer-note\">Оплата только из внутреннего кошелька.</p>
           </aside>
         </div>
         {feedback_html}
         <p class=\"layer-back\"><a href=\"/catalog\">В каталог</a> · <a href=\"/me/library/layers\">Мои пакеты</a></p>
         </div></section>",
        offer.public_book_count
    );
    let description = "Состав пакета и условия разовой покупки.";
    if viewer.is_none()
        && let Ok(id) = u64::try_from(offer.id)
    {
        let cover = offer
            .selected_book_cover_id
            .and_then(|id| u64::try_from(id).ok());
        let head = seo_head::layer_head(id, &offer.title, cover, offer.has_package_cover);
        return layout_with_seo(&offer.title, description, &content, &head);
    }
    layout(&offer.title, description, &content)
}

pub fn purchase_error(title: &str, message: &str, layer: i64) -> Html<String> {
    let content = format!(
        "<section class=\"layers-page\"><div class=\"container\"><div class=\"layer-panel layer-error\">
         <p class=\"ui-page-header__kicker\">Покупка пакета</p><h1>{}</h1><p>{}</p>
         <a class=\"ui-button ui-button--primary\" href=\"/layers/{layer}\">Вернуться к пакету</a>
         </div></div></section>",
        escape_html(title),
        escape_html(message),
    );
    layout(title, "Результат операции с пакетом.", &content)
}

fn state_label(state: &str) -> &'static str {
    match state {
        "active" => "Доступен",
        "pending" => "Оплачен · начнётся позже",
        "expired" => "Срок истёк",
        _ => "Доступ отозван",
    }
}

pub fn purchased_page(
    terms: &[LayerTermCard],
    paid_reader_available: bool,
    free_archive_available: bool,
    free_pack_archive_available: bool,
    navigation: (bool, Option<&LibraryNavigationCounts>),
) -> Html<String> {
    let mut cards = String::new();
    if terms.is_empty() {
        cards = super::library::empty_state(
            "Купленных пакетов пока нет",
            "Перейдите в каталог, чтобы выбрать книги.",
            "/catalog",
            "Открыть каталог",
        );
    }
    for term in terms {
        let title = escape_html(&term.title);
        let kind = kind_label(&term.term_kind);
        let state = state_label(&term.state);
        let dates = if let Some(expires) = &term.expires_utc {
            format!(
                "С {} по {} (UTC)",
                escape_html(&term.starts_utc),
                escape_html(expires)
            )
        } else {
            format!("С {} · бессрочно", escape_html(&term.starts_utc))
        };
        let mut archived_books = String::new();
        if !term.archived_books.is_empty() {
            archived_books.push_str("<div class=\"layer-term-archive\" data-layer-archive><strong>Сохранённые книги</strong><ul>");
            for book in &term.archived_books {
                let title = escape_html(&book.title);
                let path = match book.reader {
                    ArchivedLayerReader::Paid if paid_reader_available => Some("/read/layer"),
                    ArchivedLayerReader::FreeSingle if free_archive_available => {
                        Some("/read/layer/free")
                    }
                    ArchivedLayerReader::FreePack if free_pack_archive_available => {
                        Some("/read/layer/free")
                    }
                    _ => None,
                };
                if let Some(path) = path.filter(|_| term.state == "active") {
                    write!(
                        archived_books,
                        "<li data-layer-archived-book-id=\"{}\"><a href=\"{path}/{}\">{title}</a> <span>Удалена с сайта</span></li>",
                        book.book_id,
                        book.chapter_id
                    )
                    .expect("write owned Layer archive entry");
                } else {
                    write!(
                        archived_books,
                        "<li data-layer-archived-book-id=\"{}\">{title} <span>Удалена с сайта</span></li>",
                        book.book_id
                    )
                    .expect("write owned Layer archive label");
                }
            }
            archived_books.push_str("</ul></div>");
        }
        let read_link = match (paid_reader_available, term.first_readable_chapter) {
            (true, Some(chapter_id)) if term.state == "active" => {
                format!(
                    "<a class=\"ui-button ui-button--primary\" href=\"/read/layer/{chapter_id}\">Читать главу</a>"
                )
            }
            _ => String::new(),
        };
        write!(
            cards,
            "<article class=\"layer-panel layer-term-card\">
             <span class=\"layer-term-card__status\">{state}</span>
             <h2>{title}</h2><p>{kind}</p>
             <p class=\"layer-note\">Покупка №{} · {dates}</p>
             <p class=\"layer-term-card__price\">{}</p>
             <a class=\"ui-button ui-button--ghost\" href=\"/layers/{}\">Открыть пакет</a>
             {read_link}
             {archived_books}
             </article>",
            term.term_id,
            pc_price(term.price_minor),
            term.layer_id
        )
        .expect("write purchased Layer");
    }
    let body = if terms.is_empty() {
        cards
    } else {
        format!(
            r#"<p class="library-share-note">Здесь видны купленные сроки, продления и отозванные права.</p><div class="layer-term-grid">{cards}</div>"#
        )
    };
    super::library::secondary_page(
        "Мои пакеты доступа",
        "Покупки и оплаченные сроки пакетов.",
        "layers",
        &body,
        (navigation.0, true),
        navigation.1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_commerce::repositories::layer_storefront::{ArchivedLayerBook, StorefrontBook};

    #[test]
    fn d05_offer_uses_real_newboo_components_and_escapes_untrusted_titles() {
        let mut offer = LayerStorefront {
            id: 8,
            title: "<script>alert('bad')</script>".into(),
            owner_id: 10,
            offer_id: 20,
            version_id: 21,
            price_minor: 1234,
            term_kind: "prepaid_30d".into(),
            public_book_count: 1,
            public_books: vec![StorefrontBook {
                id: 33,
                title: "Книга <img src=x>".into(),
                has_cover: false,
            }],
            has_package_cover: false,
            selected_book_cover_id: None,
            has_access: false,
            has_lifetime_access: false,
        };
        let page = offer_page(
            &offer,
            Some(40),
            Some("csrf"),
            Some("key"),
            false,
            true,
            None,
        )
        .0;
        assert!(page.contains("layers-public-layout"));
        assert!(page.contains("layer-storefront-books"));
        assert!(page.contains(r##"href="#layer-purchase">К условиям покупки</a>"##));
        assert!(page.contains(r#"id="layer-purchase" tabindex="-1""#));
        assert!(page.contains("href=\"/books/33\""));
        assert!(page.contains("12,34 PC"));
        assert_eq!(page.matches("class=\"layer-offer__box").count(), 1);
        assert!(page.contains("Подтверждаю разовую покупку"));
        assert!(page.contains("30 дней без автоматического продления"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(page.contains("&lt;img src=x&gt;"));
        assert!(!page.contains("<script>alert"));
        assert!(!page.contains("<img src=x>"));
        let guest = offer_page(&offer, None, None, None, false, true, None).0;
        assert!(guest.contains("Войти и подписаться"));
        let guest_head = guest.split_once("</head>").unwrap().0;
        assert!(guest_head.contains("https://pandaolate.ru/layers/8"));
        assert!(guest_head.contains("https://pandaolate.ru/assets/brand/social-preview.png"));
        assert!(!guest_head.contains("csrf_token"));
        assert!(!page
            .split_once("</head>")
            .unwrap()
            .0
            .contains("property=\"og:"));
        assert_eq!(guest.matches("class=\"layer-offer__box").count(), 1);
        assert!(!guest.contains("csrf_token"));
        let without_cover = offer_page(&offer, None, None, None, false, false, None).0;
        assert!(!without_cover.contains("/layers/8/cover/main.webp"));
        offer.has_package_cover = true;
        let approved_cover = offer_page(&offer, None, None, None, false, false, None).0;
        assert!(approved_cover.contains("/layers/8/cover/main.webp"));
        assert!(approved_cover.contains("https://pandaolate.ru/layers/8/cover/main.webp"));
        offer.selected_book_cover_id = Some(33);
        let selected = offer_page(&offer, None, None, None, false, false, None).0;
        assert!(selected.contains("/covers/33/card.webp"));
        assert!(selected.contains("https://pandaolate.ru/covers/33/card.webp"));
        assert!(!selected.contains("/layers/8/cover/main.webp"));
        let disabled_guest = offer_page(&offer, None, None, None, false, false, None).0;
        assert!(disabled_guest.contains("Покупка временно отключена"));
        assert!(!disabled_guest.contains("Войти и подписаться"));
    }

    #[test]
    fn purchased_layers_use_library_shell_and_deterministic_account_return() {
        let html = purchased_page(&[], false, false, false, (true, None)).0;
        assert!(html.contains("library-v10__layout"));
        assert!(html.contains("library-account-back\" href=\"/me\""));
        assert!(html.contains("href=\"/me/library/layers\" aria-current=\"page\""));
        assert!(html.contains("href=\"/library/shared\""));
        assert!(html.contains("Купленных пакетов пока нет"));
        assert!(!html.contains("<!--LIBRARY_NAV_COUNT:"));
        assert!(!html.contains("class=\"layers-page\""));
    }

    #[test]
    fn d05_only_active_terms_with_a_live_private_reader_offer_chapter_links() {
        let mut term = LayerTermCard {
            layer_id: 7,
            title: "Мой <пакет>".into(),
            term_id: 91,
            price_minor: 125,
            term_kind: "prepaid_30d".into(),
            starts_utc: "29.10.2026 12:00".into(),
            expires_utc: Some("28.11.2026 12:00".into()),
            state: "active".into(),
            first_readable_chapter: Some(111),
            archived_books: Vec::new(),
        };
        let enabled = purchased_page(&[term.clone()], true, false, false, (true, None)).0;
        assert!(enabled.contains("href=\"/read/layer/111\""));
        assert!(enabled.contains("Читать главу"));
        assert!(enabled.contains("Мой &lt;пакет&gt;"));
        assert!(!enabled.contains("data-layer-archive"));
        assert!(!enabled.contains("<пакет>"));
        assert!(
            !purchased_page(&[term.clone()], false, false, false, (true, None))
                .0
                .contains("/read/layer/")
        );
        term.state = "expired".into();
        assert!(
            !purchased_page(&[term.clone()], true, false, false, (true, None))
                .0
                .contains("/read/layer/")
        );
        term.state = "revoked".into();
        assert!(
            !purchased_page(&[term.clone()], true, false, false, (true, None))
                .0
                .contains("/read/layer/")
        );
        term.state = "active".into();
        term.first_readable_chapter = None;
        assert!(
            !purchased_page(&[term.clone()], true, false, false, (true, None))
                .0
                .contains("/read/layer/")
        );
        term.archived_books.push(ArchivedLayerBook {
            book_id: 14,
            title: "Точная <редакция>".into(),
            chapter_id: 222,
            reader: ArchivedLayerReader::FreePack,
        });
        let blocked = purchased_page(&[term.clone()], true, true, false, (true, None)).0;
        assert!(blocked.contains("Точная &lt;редакция&gt;"));
        assert!(!blocked.contains("/read/layer/free/222"));
        assert!(
            purchased_page(&[term.clone()], false, true, true, (true, None))
                .0
                .contains("href=\"/read/layer/free/222\"")
        );
        term.state = "revoked".into();
        assert!(!purchased_page(&[term], true, true, true, (true, None))
            .0
            .contains("/read/layer/free/222"));
    }

    #[test]
    fn d05_lifetime_and_empty_offer_cannot_render_purchase_form() {
        let mut offer = LayerStorefront {
            id: 1,
            title: "Тест".into(),
            owner_id: 10,
            offer_id: 2,
            version_id: 3,
            price_minor: 100,
            term_kind: "lifetime".into(),
            public_book_count: 1,
            public_books: Vec::new(),
            has_package_cover: false,
            selected_book_cover_id: None,
            has_access: true,
            has_lifetime_access: true,
        };
        let html = offer_page(
            &offer,
            Some(12),
            Some("csrf"),
            Some("key"),
            true,
            true,
            None,
        )
        .0;
        assert!(html.contains("Этот пакет уже доступен"));
        assert!(!html.contains("layer-purchase-form"));
        offer.has_access = false;
        offer.public_book_count = 0;
        let html = offer_page(
            &offer,
            Some(12),
            Some("csrf"),
            Some("key"),
            false,
            true,
            None,
        )
        .0;
        assert!(!html.contains("layer-purchase-form"));
    }
    #[test]
    fn d05_prepaid_buyer_can_upgrade_to_lifetime_without_second_lifetime_purchase() {
        let mut offer = LayerStorefront {
            id: 17,
            title: "Книги".into(),
            owner_id: 11,
            offer_id: 29,
            version_id: 31,
            price_minor: 550,
            term_kind: "lifetime".into(),
            public_book_count: 1,
            public_books: vec![StorefrontBook {
                id: 42,
                title: "Книга".into(),
                has_cover: false,
            }],
            has_package_cover: false,
            selected_book_cover_id: None,
            has_access: true,
            has_lifetime_access: false,
        };
        let upgrade = offer_page(
            &offer,
            Some(12),
            Some("csrf"),
            Some("key"),
            false,
            true,
            None,
        )
        .0;
        assert!(upgrade.contains("layer-purchase-form"));
        assert!(upgrade.contains("Подписаться бессрочно"));
        assert!(!upgrade.contains("Этот пакет уже доступен"));

        // Once the lifetime term is paid, all further checkout paths are hidden.
        offer.has_lifetime_access = true;
        let already_owned = offer_page(
            &offer,
            Some(12),
            Some("csrf"),
            Some("key"),
            false,
            true,
            None,
        )
        .0;
        assert!(already_owned.contains("Этот пакет уже доступен"));
        assert!(!already_owned.contains("layer-purchase-form"));
    }
}
