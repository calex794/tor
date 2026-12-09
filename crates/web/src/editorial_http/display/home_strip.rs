//! Full-width, nonfinancial editorial cover shelf for the home surface.
use crate::pages;
use std::{collections::HashSet, fmt::Write as _};
use tor_ads::domain::editorial::EditorialCard;
use tor_contracts::exposure::{CardObservation, EditorialPlacement, ObservationIssuer};

pub(super) fn render(
    cards: &[EditorialCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    let mut items = String::new();
    for card in cards.iter().take(40) {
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
            r#"<article class="book-mini-card tor-promo-strip__card editorial-card" data-editorial-campaign="{}" data-editorial-book="{id}"{proof}><a data-flow-link class="book-mini-card__link" href="/books/{id}" aria-label="{title}">{cover}<div class="book-mini-card__body"><h3 class="book-mini-card__title">{title}</h3></div></a></article>"#,
            card.campaign_id,
        )
        .expect("String");
    }
    if items.is_empty() {
        return items;
    }
    format!(
        r#"<section class="tor-promo-strip editorial-promotion" data-promo-strip aria-label="Специальное предложение"><h2 class="tor-promo-strip__heading">Выбор редакции</h2><div class="tor-promo-strip__track" tabindex="0" role="region" aria-label="Продвигаемые книги">{items}</div></section>"#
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
        let markup = render(&cards, &HashSet::from([20]), None);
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
        let markup = render(&cards, &HashSet::new(), Some(&HomeIssuer));
        assert_eq!(markup.matches("data-promo-strip ").count(), 1);
        assert_eq!(markup.matches("data-editorial-campaign=").count(), 40);
        assert_eq!(markup.matches("data-flow-proof=").count(), 40);
        assert!(markup.contains("data-flow-proof=\"proof-40\""));
        assert!(!markup.contains("data-flow-proof=\"proof-41\""));
        assert!(render(&[], &HashSet::new(), None).is_empty());
    }
}
