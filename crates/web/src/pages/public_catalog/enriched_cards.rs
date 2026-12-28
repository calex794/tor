//! Catalogue-only presentation. Every displayed row was checked in the live metadata batch.
use super::{escape_html, Observer, PublicBookCard};
use crate::pages::book_card_parts::mini_cover;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};
use tor_search::domain::{
    catalog_card::CatalogCardMeta,
    seo_urls::{BookUrl, CatalogTopic, CatalogTopicKind},
};

fn cover_badges(meta: &CatalogCardMeta) -> String {
    let mut out = String::new();
    if let Some(rating) = meta.work_rating() {
        write!(out, r#"<span class="catalog-v5__overlay catalog-v5__rating" title="Оценка произведения">★ {rating}</span>"#).expect("String");
    }
    let age = match meta.age.as_str() {
        "adult" => "18+",
        "pro_adult" => "21+",
        _ => "",
    };
    if !age.is_empty() {
        write!(
            out,
            r#"<span class="catalog-v5__overlay catalog-v5__age">{age}</span>"#
        )
        .expect("String");
    }
    if let Some(creator) = meta
        .creator_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        let label = if meta.creator_is_translator {
            "Переводчик"
        } else {
            "Опубликовал"
        };
        write!(out, r#"<span class="catalog-v5__overlay catalog-v5__creator" title="{label}: {}">{}</span>"#, escape_html(creator), escape_html(creator)).expect("String");
    }
    write!(out, r#"<span class="catalog-v5__overlay catalog-v5__chapters" title="Опубликованных глав">{} гл.</span>"#, meta.chapter_count).expect("String");
    out
}

fn taxonomy(out: &mut String, kind: CatalogTopicKind, values: &[String]) {
    for value in values
        .iter()
        .filter(|value| !value.trim().is_empty())
        .take(8)
    {
        let label = escape_html(value);
        if let Some(topic) = CatalogTopic::new(kind, value) {
            let href = escape_html(&topic.path());
            write!(
                out,
                r#"<a class="catalog-v5__term" href="{href}">{label}</a>"#
            )
            .expect("String");
        } else {
            write!(out, r#"<span class="catalog-v5__term">{label}</span>"#).expect("String");
        }
    }
}

fn language(value: &str) -> &str {
    match value {
        "zh" => "Китайский",
        "ko" => "Корейский",
        "ja" => "Японский",
        "en" => "Английский",
        "ru" => "Русский",
        "vi" => "Вьетнамский",
        other => other,
    }
}

fn detail(meta: &CatalogCardMeta, book: &PublicBookCard, href: &str) -> String {
    let mut out = String::from(r#"<div class="catalog-v5__list-detail">"#);
    let alternative = std::iter::once(&meta.original_title)
        .chain(meta.alternative_titles.iter())
        .find(|value| !value.trim().is_empty() && *value != &book.title);
    if let Some(title) = alternative {
        write!(
            out,
            r#"<p class="catalog-v5__original">{}</p>"#,
            escape_html(title)
        )
        .expect("String");
    }
    let status = match meta.project_status.as_str() {
        "ongoing" => "В процессе",
        "completed" => "Завершён",
        "paused" => "Приостановлен",
        "planned" => "Запланирован",
        _ => "",
    };
    if !meta.original_language.trim().is_empty() || !status.is_empty() {
        let origin = escape_html(language(&meta.original_language));
        write!(
            out,
            r#"<p class="catalog-v5__facts"><span>{origin}</span> <span>{status}</span></p>"#
        )
        .expect("String");
    }
    if let Some(rating) = meta.translation_rating() {
        write!(
            out,
            r#"<p class="catalog-v5__facts">Оценка перевода: ★ {rating}</p>"#
        )
        .expect("String");
    }
    if !meta.description.trim().is_empty() {
        let preview: String = meta.description.chars().take(240).collect();
        if preview.len() < meta.description.len() || meta.description_truncated {
            write!(out, r#"<details class="catalog-v5__description"><summary><span class="catalog-v5__preview">{}…</span><span class="catalog-v5__expand">Описание</span></summary><p>{}</p>"#, escape_html(&preview), escape_html(&meta.description)).expect("String");
            if meta.description_truncated {
                write!(
                    out,
                    r#"<a href="{href}">Полное описание на странице книги</a>"#
                )
                .expect("String");
            }
            out.push_str("</details>");
        } else {
            write!(
                out,
                r#"<p class="catalog-v5__description">{}</p>"#,
                escape_html(&meta.description)
            )
            .expect("String");
        }
    }
    if let Some(date) = &meta.last_release_utc {
        write!(
            out,
            r#"<p class="catalog-v5__facts">Обновлено: {} UTC</p>"#,
            escape_html(date)
        )
        .expect("String");
    }
    out.push_str(r#"<div class="catalog-v5__terms">"#);
    taxonomy(&mut out, CatalogTopicKind::Genre, &book.genres);
    taxonomy(&mut out, CatalogTopicKind::Tag, &meta.tags);
    taxonomy(&mut out, CatalogTopicKind::Fandom, &meta.fandoms);
    out.push_str("</div></div>");
    out
}

pub(super) fn render(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
    metadata: &BTreeMap<u64, CatalogCardMeta>,
) -> String {
    if books.is_empty() {
        return super::cards::catalog_cards(books, covers, observer);
    }
    let mut out = String::from(r#"<div class="catalog-grid">"#);
    for book in books {
        let (Some(url), Some(meta)) = (BookUrl::from_id(book.id), metadata.get(&book.id)) else {
            continue;
        };
        let href = url.path();
        let title = escape_html(&book.title);
        let cover = mini_cover(book.id, covers.contains(&book.id));
        let genres = book
            .genres
            .iter()
            .filter(|value| !value.trim().is_empty())
            .take(3)
            .map(|value| escape_html(value))
            .collect::<Vec<_>>()
            .join(" · ");
        let mut reader = String::new();
        if meta.saved || meta.read_count > 0 || meta.new_chapters > 0 {
            reader.push_str(r#"<div class="catalog-v5__reader">"#);
            if meta.saved {
                reader.push_str("<span>В библиотеке</span>");
            }
            if meta.read_count > 0 {
                write!(
                    reader,
                    "<span>Прочитано {}/{}</span>",
                    meta.read_count, meta.chapter_count
                )
                .expect("String");
            }
            if meta.new_chapters > 0 {
                write!(reader, "<strong>Новых глав {}</strong>", meta.new_chapters)
                    .expect("String");
            }
            reader.push_str("</div>");
        }
        let observation = observer
            .and_then(|(issuer, surface)| {
                Some(crate::flow_exposure::attributes(
                    Some(issuer),
                    tor_contracts::exposure::CardObservation {
                        book_id: i64::try_from(book.id).ok()?,
                        surface,
                        editorial: None,
                    },
                ))
            })
            .unwrap_or_default();
        write!(out, r#"<article class="book-mini-card book-mini-card--compact" data-catalog-meta{observation}><a class="book-mini-card__link catalog-v5__cover-link" data-flow-link href="{href}" aria-label="{title}">{cover}{}</a><div class="book-mini-card__body"><h3 class="book-mini-card__title" title="{title}"><a data-flow-link href="{href}">{title}</a></h3><div class="book-mini-card__meta">{genres}</div>{reader}{}</div></article>"#, cover_badges(meta), detail(meta, book, &href)).expect("String");
    }
    out.push_str("</div>");
    out
}
