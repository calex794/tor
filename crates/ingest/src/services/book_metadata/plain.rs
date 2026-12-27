//! Plain-text extraction from explicitly scoped Rulate metadata fragments.
use super::html::{Scanner, Tag, Token};
use super::MetadataError;

const MAX_TEXT_BYTES: usize = 128 * 1024;

#[derive(Default)]
pub(super) struct Text {
    value: String,
    separator: u8,
}

impl Text {
    pub fn separator(&mut self, amount: u8) {
        self.separator = self.separator.max(amount);
    }

    pub fn push(&mut self, raw: &str) -> Result<(), MetadataError> {
        for ch in decode_entities(raw).chars() {
            if ch.is_whitespace() {
                self.separator(1);
                continue;
            }
            if ch.is_control() {
                return Err(MetadataError::InvalidCard);
            }
            if !self.value.is_empty() {
                self.value.push_str(match self.separator {
                    1 => " ",
                    2 => "\n",
                    3 => "\n\n",
                    _ => "",
                });
            }
            self.separator = 0;
            self.value.push(ch);
            if self.value.len() > MAX_TEXT_BYTES {
                return Err(MetadataError::TooLarge);
            }
        }
        Ok(())
    }

    pub fn finish(self) -> String {
        self.value
    }
}

pub(super) fn description(region: &str) -> Result<Option<String>, MetadataError> {
    let mut scanner = Scanner::new(region);
    let mut output = Text::default();
    let mut skip: Option<(&str, usize)> = None;
    while let Some(token) = scanner.next()? {
        if let Some((name, depth)) = skip {
            if let Token::Tag(tag) = token {
                if tag.is(name) {
                    if tag.closing && depth == 1 {
                        skip = None;
                        output.separator(3);
                    } else {
                        skip = Some((name, if tag.closing { depth - 1 } else { depth + 1 }));
                    }
                }
            }
            continue;
        }
        match token {
            Token::Text(raw) => output.push(raw)?,
            Token::Tag(tag) => {
                if !tag.closing && ignored_block(&tag) {
                    skip = Some((tag.name, 1));
                } else if tag.is("br") {
                    output.separator(2);
                } else if [
                    "p",
                    "div",
                    "blockquote",
                    "li",
                    "h1",
                    "h2",
                    "h3",
                    "h4",
                    "hr",
                    "tr",
                    "section",
                ]
                .iter()
                .any(|name| tag.is(name))
                {
                    output.separator(3);
                } else if tag.is("td") || tag.is("th") {
                    output.separator(1);
                }
            }
            Token::JsonLd(_) => {}
        }
    }
    if skip.is_some() {
        return Err(MetadataError::InvalidCard);
    }
    let value = output.finish();
    Ok((!value.is_empty()).then_some(value))
}

fn ignored_block(tag: &Tag<'_>) -> bool {
    (tag.is("table") && tag.has_class("book-table"))
        || ["svg", "form", "object", "button"]
            .iter()
            .any(|name| tag.is(name))
}

// The card uses ordinary escaped text, punctuation entities and numeric
// references. Unknown named entities remain literal text, never markup.
fn decode_entities(mut raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    while let Some(index) = raw.find('&') {
        result.push_str(&raw[..index]);
        raw = &raw[index + 1..];
        let end = raw.as_bytes().iter().take(32).position(|b| *b == b';');
        if let Some(end) = end {
            let name = &raw[..end];
            if let Some(ch) = entity(name) {
                result.push(ch);
                raw = &raw[end + 1..];
                continue;
            }
        }
        result.push('&');
    }
    result.push_str(raw);
    result
}

fn entity(name: &str) -> Option<char> {
    if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    }
    if let Some(decimal) = name.strip_prefix('#') {
        return decimal.parse::<u32>().ok().and_then(char::from_u32);
    }
    Some(match name {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "laquo" => '«',
        "raquo" => '»',
        "ldquo" => '“',
        "rdquo" => '”',
        "lsquo" => '‘',
        "rsquo" => '’',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "bull" => '•',
        "middot" => '·',
        "times" => '×',
        "minus" => '−',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_paragraphs_and_removes_only_known_promo_and_active_blocks() {
        let html = r#"<p>Раз&nbsp; &amp; два<br>Три &#8212; четыре.</p>
<p><strong>Пять</strong>.</p><table class="book-table"><tr><td>Реклама</td></tr></table>
<p>Шесть <script>bad()</script>&lt;семь&gt; &#x1F600;</p>"#;
        assert_eq!(
            description(html).unwrap().as_deref(),
            Some("Раз & два\nТри — четыре.\n\nПять.\n\nШесть <семь> 😀")
        );
    }

    #[test]
    fn does_not_silently_truncate_to_the_form_limit() {
        let content = "а".repeat(4500);
        let html = format!("<p>{content}</p>");
        assert_eq!(
            description(&html).unwrap().as_deref(),
            Some(content.as_str())
        );
    }
}
