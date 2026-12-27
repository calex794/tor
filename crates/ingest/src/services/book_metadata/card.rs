//! Extracts the fields of the observed Rulate book-card HTML, never the
//! recommendations, chapter list, profile, review or unrelated page content.
use super::html::{self, Scanner, Token};
use super::plain::{self, Text};
use super::{MetadataError, rulate_path};

pub(super) const MAX_TERMS: usize = 128;
pub(super) const MAX_LABEL_CHARS: usize = 200;

#[derive(Default)]
pub(super) struct Fields {
    pub description: Option<String>,
    pub taxonomy: Option<Taxonomy>,
}

#[derive(Default)]
pub(super) struct Taxonomy {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub fandoms: Vec<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Genre,
    Tag,
    Fandom,
}

pub(super) fn extract(page: &str) -> Result<Fields, MetadataError> {
    let Some(info) = html::unique_region(page, "div", |tag| tag.attr("id") == Some("Info"))?
    else {
        return Ok(Fields::default());
    };
    let description = match html::unique_region(info, "div", |tag| {
        tag.attr("id") == Some("book-description-content")
    })? {
        Some(region) => plain::description(region)?,
        None => None,
    };
    // These are actual Rulate card containers, not global searches for links.
    let taxonomy = match html::unique_region(info, "div", |tag| tag.has_class("bk-hero-main"))? {
        Some(hero) => match html::unique_region(hero, "div", |tag| tag.has_class("bk-taxo"))? {
            Some(region) => Some(parse_taxonomy(region)?),
            None => None,
        },
        None => None,
    };
    Ok(Fields {
        description,
        taxonomy,
    })
}

fn parse_taxonomy(region: &str) -> Result<Taxonomy, MetadataError> {
    let mut scanner = Scanner::new(region);
    let mut result = Taxonomy::default();
    let mut active: Option<(Kind, Text)> = None;
    while let Some(token) = scanner.next()? {
        match token {
            Token::Tag(tag) if tag.is("a") => {
                if tag.closing {
                    if let Some((kind, text)) = active.take() {
                        let output = match kind {
                            Kind::Genre => &mut result.genres,
                            Kind::Tag => &mut result.tags,
                            Kind::Fandom => &mut result.fandoms,
                        };
                        add_candidate(output, text.finish())?;
                    }
                } else {
                    if active.is_some() {
                        return Err(MetadataError::InvalidCard);
                    }
                    if tag.has_class("badge") {
                        if let Some(kind) = tag.attr("href").and_then(taxonomy_kind) {
                            active = Some((kind, Text::default()));
                        }
                    }
                }
            }
            Token::Text(raw) => {
                if let Some((_, text)) = &mut active {
                    text.push(raw)?;
                }
            }
            _ => {}
        }
    }
    if active.is_some() {
        return Err(MetadataError::InvalidCard);
    }
    Ok(result)
}

/// Keep every bounded candidate for later mapping/selection in TOR. In
/// particular do not cut at the first five visible badges or the form's 8.
pub(super) fn add_candidate(
    output: &mut Vec<String>,
    candidate: String,
) -> Result<(), MetadataError> {
    if candidate.is_empty() {
        return Ok(());
    }
    if candidate.chars().count() > MAX_LABEL_CHARS || candidate.chars().any(char::is_control) {
        return Err(MetadataError::TooLarge);
    }
    let key = candidate.to_lowercase();
    if output.iter().any(|existing| existing.to_lowercase() == key) {
        return Ok(());
    }
    if output.len() >= MAX_TERMS {
        return Err(MetadataError::TooLarge);
    }
    output.push(candidate);
    Ok(())
}

fn taxonomy_kind(href: &str) -> Option<Kind> {
    let path = if href.starts_with('/') && !href.starts_with("//") {
        href
    } else {
        rulate_path(href).ok()?
    };
    let query = path
        .strip_prefix("/search?")
        .or_else(|| path.strip_prefix("/search/?"))?;
    let (param, id) = query.split_once('=')?;
    if id.is_empty() || id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match param.to_ascii_lowercase().as_str() {
        "genres%5b0%5d" | "genres[0]" => Some(Kind::Genre),
        "tags%5b0%5d" | "tags[0]" => Some(Kind::Tag),
        "fandoms%5b0%5d" | "fandoms[0]" => Some(Kind::Fandom),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_collapsed_taxonomy_and_keeps_fandom_aliases_together() {
        let page = r#"<div class="bk-taxo"><a class="badge" href="/search?tags[0]=1">Вне карточки</a></div>
<div id="Info"><div class="bk-hero-main"><div class="bk-taxo">
<div class="bk-tx"><span class="bk-tx-lbl">Фэндом</span><span class="bk-tx-list">
<a class="badge" href="https://tl.rulate.ru/search?fandoms%5B0%5D=6">Marvel Comics / Вселенная Марвел</a>
<a class="badge bk-tx-x" href="/search?fandoms[0]=36">DC Comics / DC Universe</a>
<a class="badge bk-tx-x" href="/search?fandoms[0]=822">SCP / Фонд SCP</a>
<a class="badge" href="https://evil.example/search?fandoms[0]=2">Чужой</a>
<a class="badge" href="/search?fandoms[0]=2&tags[0]=1">Неоднозначный</a>
<button type="button" class="bk-tx-more">+2</button></span></div>
</div></div><div id="book-description-content"><p>Сюжет</p>
<table class="book-table"><tr><td><a class="badge" href="/search?tags[0]=9">Реклама</a></td></tr></table>
</div></div>"#;
        let fields = extract(page).unwrap();
        assert_eq!(fields.description.as_deref(), Some("Сюжет"));
        let taxonomy = fields.taxonomy.unwrap();
        assert!(taxonomy.tags.is_empty());
        assert_eq!(
            taxonomy.fandoms,
            vec![
                "Marvel Comics / Вселенная Марвел".to_owned(),
                "DC Comics / DC Universe".to_owned(),
                "SCP / Фонд SCP".to_owned(),
            ]
        );
    }

    #[test]
    fn rejects_ambiguous_description_and_does_not_import_from_inert_markup() {
        let page = r#"<div id="Info"><div id="book-description-content">one</div>
<div id="book-description-content">two</div></div>"#;
        assert!(matches!(extract(page), Err(MetadataError::AmbiguousCard)));
        let page = r#"<div id="Info"><template><div id="book-description-content">fake</div></template>
<div id="book-description-content"><p>real</p></div></div>"#;
        let fields = extract(page).unwrap();
        assert_eq!(fields.description.as_deref(), Some("real"));
        assert!(fields.taxonomy.is_none());
    }

    #[test]
    fn preserves_terms_above_form_limit_and_refuses_unbounded_terms() {
        let mut candidates = Vec::new();
        for index in 0..MAX_TERMS {
            add_candidate(&mut candidates, format!("тег {index}")).unwrap();
        }
        assert_eq!(candidates.len(), MAX_TERMS);
        assert_eq!(add_candidate(&mut candidates, "ТЕГ 0".into()), Ok(()));
        assert_eq!(
            add_candidate(&mut candidates, "лишний".into()),
            Err(MetadataError::TooLarge)
        );
    }
}
