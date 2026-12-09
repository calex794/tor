//! Full-width, nonfinancial editorial cover shelf for the home surface.
use crate::pages;
use std::{collections::HashSet, fmt::Write as _};
use tor_ads::domain::editorial::EditorialCard;
use tor_contracts::exposure::{
    CardObservation, EditorialPlacement, ExposureSurface, ObservationIssuer,
};

pub(super) fn render(
    cards: &[EditorialCard],
    organic: &[(i64, String)],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if cards.is_empty() {
        return String::new();
    }
    let mut items = String::new();
    let mut used = HashSet::new();
    for card in cards.iter().take(40) {
        if !used.insert(card.book_id) {
            continue;
        }
        let title = pages::escape_html(&card.title);
        let id = card.book_id;
        let has_cover = u64::try_from(id).is_ok_and(|id| covers.contains(&id));
        let cover = pages::book_card_parts::mini_cover(id, has_cover);
        let proof = issuer
            .and_then(|issuer| {
                issuer.issue(CardObservation {
                    book_id: id,
                    surface: card.slot.surface(),
                    editorial: Some(EditorialPlacement {
                        campaign_id: card.campaign_id,
                        revision: card.revision,
                        slot: card.slot,
                    }),
                })
            })
            .map(|proof| format!(" data-flow-proof=\"{}\"", pages::escape_html(&proof)))
            .unwrap_or_default();
        write!(
            items,
            r#"<article class="book-mini-card tor-promo-strip__card editorial-card" data-editorial-campaign="{}" data-editorial-book="{id}"{proof}><a data-flow-link class="book-mini-card__link" href="/books/{id}" aria-label="{title}">{cover}<div class="book-mini-card__body"><h3 class="book-mini-card__title">{title}</h3><span class="book-mini-card__meta">Выбор редакции</span></div></a></article>"#,
            card.campaign_id,
        )
        .expect("String");
    }
    for (id, title) in organic {
        if used.len() >= 40 {
            break;
        }
        if *id > 0 && used.insert(*id) {
            items.push_str(&organic_card(*id, title, covers, issuer));
        }
    }
    format!(
        r#"<section class="tor-promo-strip editorial-promotion" data-promo-strip aria-label="Специальное предложение"><h2 class="tor-promo-strip__heading">Книжная витрина</h2><div class="tor-promo-strip__track" tabindex="0" role="region" aria-label="Выбор редакции и книги из каталога">{items}</div></section>"#
    )
}

fn organic_card(
    id: i64,
    title: &str,
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    let title = pages::escape_html(title);
    let has_cover = u64::try_from(id).is_ok_and(|id| covers.contains(&id));
    let cover = pages::book_card_parts::mini_cover(id, has_cover);
    let proof = issuer
        .and_then(|issuer| {
            issuer.issue(CardObservation {
                book_id: id,
                surface: ExposureSurface::Home,
                editorial: None,
            })
        })
        .map(|proof| format!(" data-flow-proof=\"{}\"", pages::escape_html(&proof)))
        .unwrap_or_default();
    format!(
        r#"<article class="book-mini-card tor-promo-strip__card" data-home-organic-book="{id}"{proof}><a data-flow-link class="book-mini-card__link" href="/books/{id}" aria-label="{title}">{cover}<div class="book-mini-card__body"><h3 class="book-mini-card__title">{title}</h3><span class="book-mini-card__meta">Из каталога</span></div></a></article>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_contracts::exposure::PromotionSlot;

    #[test]
    fn home_strip_has_accessible_escaped_book_offers() {
        let cards = vec![
            EditorialCard {
                campaign_id: 15,
                revision: 3,
                book_id: 20,
                title: "<script>Акция & книга".into(),
                slot: PromotionSlot::HomePromoStrip,
            },
            EditorialCard {
                campaign_id: 16,
                revision: 1,
                book_id: 21,
                title: "Другая книга".into(),
                slot: PromotionSlot::HomePromoStrip,
            },
        ];
        let markup = render(&cards, &[], &HashSet::from([20]), None);
        assert!(markup.contains("data-promo-strip"));
        assert!(markup.contains("aria-label=\"Специальное предложение\""));
        assert_eq!(markup.matches("data-editorial-campaign=").count(), 2);
        assert!(markup.contains("/books/20"));
        assert!(markup.contains("/books/21"));
        assert!(markup.contains("/covers/20/card.webp"));
        assert!(!markup.contains("/covers/21/card.webp"));
        assert!(markup.contains("Нет обложки"));
        assert!(markup.contains("&lt;script&gt;Акция &amp; книга"));
        assert!(!markup.contains("<script>"));
        assert!(!markup.contains("data-flow-proof"));
    }

    #[test]
    fn home_strip_fills_only_vacancies_without_fake_campaigns() {
        struct MixedIssuer;
        impl ObservationIssuer for MixedIssuer {
            fn issue(&self, card: CardObservation) -> Option<String> {
                assert_eq!(card.surface, ExposureSurface::Home);
                assert_eq!(card.editorial.is_some(), card.book_id == 1);
                Some(format!("proof-{}", card.book_id))
            }
        }
        let cards = [EditorialCard {
            campaign_id: 7,
            revision: 1,
            book_id: 1,
            title: "Featured".into(),
            slot: PromotionSlot::HomePromoStrip,
        }];
        let organic = (1..=42)
            .map(|id| (id, format!("Organic {id}")))
            .collect::<Vec<_>>();
        let markup = render(&cards, &organic, &HashSet::new(), Some(&MixedIssuer));
        assert_eq!(markup.matches("data-editorial-campaign=").count(), 1);
        assert_eq!(markup.matches("data-home-organic-book=").count(), 39);
        assert_eq!(markup.matches("data-flow-proof=").count(), 40);
        assert!(!markup.contains("data-home-organic-book=\"1\""));
        assert!(!markup.contains("data-home-organic-book=\"41\""));
        assert!(render(&[], &organic, &HashSet::new(), None).is_empty());
    }

    #[test]
    fn home_strip_caps_and_attributes_each_card_independently() {
        struct HomeIssuer;
        impl ObservationIssuer for HomeIssuer {
            fn issue(&self, card: CardObservation) -> Option<String> {
                let editorial = card.editorial.unwrap();
                assert_eq!(editorial.slot, PromotionSlot::HomePromoStrip);
                assert_eq!(editorial.campaign_id, card.book_id);
                Some(format!("proof-{}", card.book_id))
            }
        }
        let cards = (1..=42)
            .map(|id| EditorialCard {
                campaign_id: id,
                revision: 1,
                book_id: id,
                title: format!("Book {id}"),
                slot: PromotionSlot::HomePromoStrip,
            })
            .collect::<Vec<_>>();
        let markup = render(&cards, &[], &HashSet::new(), Some(&HomeIssuer));
        assert_eq!(markup.matches("data-promo-strip ").count(), 1);
        assert_eq!(markup.matches("data-editorial-campaign=").count(), 40);
        assert_eq!(markup.matches("data-flow-proof=").count(), 40);
        assert!(markup.contains("data-flow-proof=\"proof-40\""));
        assert!(!markup.contains("data-flow-proof=\"proof-41\""));
        assert!(render(&[], &[], &HashSet::new(), None).is_empty());
    }
}
