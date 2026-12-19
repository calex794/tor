//! Fill server-owned homepage cover markers in a single pass.
use axum::response::Html;
use std::collections::HashMap;
use tor_search::repositories::showcases::HomeCardMeta;

const PREFIX: &str = "<!--HOME_CARD_META:";

pub(crate) fn attach(html: Html<String>, metadata: &[HomeCardMeta]) -> Html<String> {
    let by_id = metadata
        .iter()
        .map(|row| (row.book_id, row))
        .collect::<HashMap<_, _>>();
    let mut parts = html.0.split(PREFIX);
    let mut rendered = String::with_capacity(html.0.len());
    rendered.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let Some((raw, suffix)) = part.split_once("-->") else {
            rendered.push_str(PREFIX);
            rendered.push_str(part);
            continue;
        };
        if let Some(row) = raw.parse::<u64>().ok().and_then(|id| by_id.get(&id)) {
            if let Some(age @ (18 | 21)) = row.age {
                rendered.push_str(&format!(
                    r#"<span class="home-cover-age home-age-{age}" aria-label="Возрастное ограничение {age}+">{age}+</span>"#
                ));
            }
            if let Some(name) = row
                .public_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            {
                let role = if row.translator {
                    "Переводчик"
                } else {
                    "Публикатор"
                };
                let name = crate::pages::escape_html(name);
                rendered.push_str(&format!(
                    r#"<span class="home-cover-publisher" title="{role}: {name}">{name}</span>"#
                ));
            }
        }
        rendered.push_str(suffix);
    }
    Html(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_18_and_21_are_marked_and_public_names_are_escaped() {
        let rows = [
            HomeCardMeta {
                book_id: 1,
                age: None,
                public_name: Some("<nick>".into()),
                translator: true,
            },
            HomeCardMeta {
                book_id: 2,
                age: Some(18),
                public_name: None,
                translator: false,
            },
            HomeCardMeta {
                book_id: 3,
                age: Some(21),
                public_name: Some("Publisher".into()),
                translator: false,
            },
            HomeCardMeta {
                book_id: 4,
                age: Some(16),
                public_name: None,
                translator: false,
            },
        ];
        let html = attach(
            Html("<!--HOME_CARD_META:1--><!--HOME_CARD_META:2--><!--HOME_CARD_META:3--><!--HOME_CARD_META:4--><!--HOME_CARD_META:99-->".into()),
            &rows,
        )
        .0;
        assert_eq!(html.matches("home-cover-age ").count(), 2);
        assert!(html.contains("18+"));
        assert!(html.contains("21+"));
        assert!(!html.contains("16+"));
        assert!(html.contains("Переводчик: &lt;nick&gt;"));
        assert!(html.contains("Публикатор: Publisher"));
        assert!(!html.contains("<nick>"));
        assert!(!html.contains(PREFIX));
    }
}
