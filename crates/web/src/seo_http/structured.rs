//! Schema.org only at already authorized canonical call sites.
use serde_json::{json, Value};

pub(crate) fn graph(kind: &str, name: &str, url: &str, parent: Option<(&str, &str)>) -> String {
    if name.trim().is_empty() {
        return String::new();
    }
    let Some((origin, _)) = url.strip_prefix("https://").and_then(|s| s.split_once('/')) else {
        return String::new();
    };
    let mut entity = json!({"@type":kind, "url":url, "name":name});
    let mut crumbs = vec![
        entry(1, "Главная", &format!("https://{origin}/")),
        entry(2, "Каталог", &format!("https://{origin}/catalog")),
    ];
    if let Some((title, book)) = parent {
        entity["isPartOf"] = json!({"@type":"Book","name":title,"url":book});
        crumbs.push(entry(3, title, book));
    }
    crumbs.push(entry(crumbs.len() + 1, name, url));
    let graph = json!({
        "@context":"https://schema.org",
        "@graph":[entity, {"@type":"BreadcrumbList","itemListElement":crumbs}]
    });
    let text = graph
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    format!(r#"<script type="application/ld+json">{text}</script>"#)
}

fn entry(position: usize, name: &str, item: &str) -> Value {
    json!({"@type":"ListItem","position":position,"name":name,"item":item})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_links_book_without_body_or_review_and_cannot_end_script() {
        let title = "</script><img src=x>&";
        let parent = "https://pandaolate.ru/books/4";
        let url = "https://pandaolate.ru/reader/8";
        let html = graph("Chapter", title, url, Some(("Книга", parent)));
        assert_eq!(html.matches("</script>").count(), 1);
        assert!(!html.contains("<img") && !html.contains("aggregateRating"));
        let raw = html
            .split_once('>')
            .unwrap()
            .1
            .strip_suffix("</script>")
            .unwrap();
        let data: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(data["@graph"][0]["name"], title);
        assert_eq!(data["@graph"][0]["isPartOf"]["url"], parent);
        assert_eq!(data["@graph"][1]["itemListElement"][3]["item"], url);
    }
}
