//! Narrow HTML tokenizer for metadata extraction, not a browser or HTML renderer.
//! No external entities, network, DOM execution or rendering. Raw and inert
//! elements are skipped; the parser refuses malformed framing.
use super::MetadataError;

const MAX_SCRIPTS: usize = 64;
const MAX_JSON_BYTES: usize = 512 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Tag<'a> {
    pub name: &'a str,
    attrs: &'a str,
    pub closing: bool,
    pub start: usize,
    pub end: usize,
}

impl<'a> Tag<'a> {
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    pub fn attr(&self, name: &str) -> Option<&'a str> {
        attribute(self.attrs, name)
    }

    pub fn has_class(&self, name: &str) -> bool {
        self.attr("class")
            .is_some_and(|classes| classes.split_ascii_whitespace().any(|class| class == name))
    }
}

pub(super) enum Token<'a> {
    Tag(Tag<'a>),
    Text(&'a str),
    JsonLd(&'a str),
}

pub(super) struct Scanner<'a> {
    page: &'a str,
    lower: String,
    offset: usize,
    template_depth: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(page: &'a str) -> Self {
        Self {
            page,
            lower: page.to_ascii_lowercase(),
            offset: 0,
            template_depth: 0,
        }
    }

    pub fn next(&mut self) -> Result<Option<Token<'a>>, MetadataError> {
        while self.offset < self.page.len() {
            let from = self.offset;
            let start = self.lower[from..]
                .find('<')
                .map_or(self.page.len(), |relative| from + relative);
            if start > from {
                self.offset = start;
                if self.template_depth == 0 {
                    return Ok(Some(Token::Text(&self.page[from..start])));
                }
                continue;
            }
            if self.lower[start..].starts_with("<!--") {
                let end = self.lower[start + 4..]
                    .find("-->")
                    .ok_or(MetadataError::InvalidCard)?;
                self.offset = start + 4 + end + 3;
                continue;
            }
            let mut name_start = start + 1;
            let closing = self.lower.as_bytes().get(name_start) == Some(&b'/');
            if closing {
                name_start += 1;
            }
            let first = self.lower.as_bytes().get(name_start).copied();
            if !first.is_some_and(|byte| byte.is_ascii_alphabetic()) {
                if matches!(first, Some(b'!' | b'?')) {
                    self.offset = tag_end(&self.lower, name_start)? + 1;
                } else {
                    self.offset = start + 1;
                    if self.template_depth == 0 {
                        return Ok(Some(Token::Text(&self.page[start..self.offset])));
                    }
                }
                continue;
            }
            let name_end = name_start
                + self.lower.as_bytes()[name_start..]
                    .iter()
                    .take_while(|b| !b.is_ascii_whitespace() && !matches!(**b, b'/' | b'>'))
                    .count();
            let name = &self.lower[name_start..name_end];
            let end = tag_end(&self.lower, name_end)?;
            self.offset = end + 1;
            if name == "template" {
                if closing {
                    self.template_depth = self.template_depth.saturating_sub(1);
                } else {
                    self.template_depth += 1;
                }
                continue;
            }
            if !closing && name == "plaintext" {
                self.offset = self.page.len();
                break;
            }
            if !closing
                && matches!(
                    name,
                    "script"
                        | "style"
                        | "textarea"
                        | "title"
                        | "xmp"
                        | "iframe"
                        | "noembed"
                        | "noframes"
                        | "noscript"
                )
            {
                let raw_start = self.offset;
                let close = raw_end(&self.lower, name, raw_start)?;
                self.offset = tag_end(&self.lower, close + 2 + name.len())? + 1;
                if name == "script"
                    && self.template_depth == 0
                    && attribute(&self.page[name_end..end], "type")
                        .is_some_and(|value| value.eq_ignore_ascii_case("application/ld+json"))
                {
                    if close - raw_start > MAX_JSON_BYTES {
                        return Err(MetadataError::TooLarge);
                    }
                    return Ok(Some(Token::JsonLd(&self.page[raw_start..close])));
                }
                continue;
            }
            if self.template_depth == 0 {
                return Ok(Some(Token::Tag(Tag {
                    name: &self.page[name_start..name_end],
                    attrs: &self.page[name_end..end],
                    closing,
                    start,
                    end: self.offset,
                })));
            }
        }
        Ok(None)
    }
}

pub(super) fn json_ld_scripts(page: &str) -> Result<Vec<&str>, MetadataError> {
    let mut scanner = Scanner::new(page);
    let mut scripts = Vec::new();
    while let Some(token) = scanner.next()? {
        if let Token::JsonLd(raw) = token {
            if scripts.len() >= MAX_SCRIPTS {
                return Err(MetadataError::TooLarge);
            }
            scripts.push(raw);
        }
    }
    Ok(scripts)
}

/// Find one explicitly marked element. Nested same-name elements are
/// counted, while fake markers in comments/raw text/templates never appear.
pub(super) fn unique_region<'a>(
    page: &'a str,
    name: &str,
    matches: impl Fn(&Tag<'_>) -> bool,
) -> Result<Option<&'a str>, MetadataError> {
    let mut scanner = Scanner::new(page);
    let mut depth = 0usize;
    let mut start = 0;
    let mut found = None;
    while let Some(token) = scanner.next()? {
        let Token::Tag(tag) = token else {
            continue;
        };
        if !tag.is(name) {
            continue;
        }
        if tag.closing {
            if depth > 0 {
                depth -= 1;
                if depth == 0 {
                    found = Some(&page[start..tag.start]);
                }
            }
        } else {
            if matches(&tag) {
                if depth > 0 || found.is_some() {
                    return Err(MetadataError::AmbiguousCard);
                }
                start = tag.end;
                depth = 1;
            } else if depth > 0 {
                depth += 1;
            }
        }
    }
    if depth != 0 {
        return Err(MetadataError::InvalidCard);
    }
    Ok(found)
}

fn tag_end(page: &str, from: usize) -> Result<usize, MetadataError> {
    let mut quote = None;
    for (delta, byte) in page.as_bytes()[from..].iter().copied().enumerate() {
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
        } else if byte == b'>' {
            return Ok(from + delta);
        }
    }
    Err(MetadataError::InvalidCard)
}

fn raw_end(page: &str, name: &str, mut from: usize) -> Result<usize, MetadataError> {
    let needle = format!("</{name}");
    while let Some(relative) = page[from..].find(&needle) {
        let index = from + relative;
        let after = index + needle.len();
        if page
            .as_bytes()
            .get(after)
            .is_some_and(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
        {
            return Ok(index);
        }
        from = after;
    }
    Err(MetadataError::InvalidCard)
}

/// Exact attribute lookup. Duplicate occurrences of the requested name
/// are ambiguous. Do not interpret text embedded in quoted attributes as tags.
fn attribute<'a>(mut attrs: &'a str, expected: &str) -> Option<&'a str> {
    let mut found = None;
    while !attrs.is_empty() {
        attrs = attrs.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if attrs.is_empty() {
            break;
        }
        let name_end = attrs
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '/'))
            .unwrap_or(attrs.len());
        if name_end == 0 {
            return None;
        }
        let name = &attrs[..name_end];
        attrs = attrs[name_end..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let value = if let Some(rest) = attrs.strip_prefix('=') {
            attrs = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if let Some(quote) = attrs
                .as_bytes()
                .first()
                .copied()
                .filter(|b| matches!(b, b'\'' | b'"'))
            {
                let end = attrs[1..].find(char::from(quote))?;
                let value = &attrs[1..end + 1];
                attrs = &attrs[end + 2..];
                value
            } else {
                let end = attrs
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(attrs.len());
                let value = &attrs[..end];
                attrs = &attrs[end..];
                value
            }
        } else {
            ""
        };
        if name.eq_ignore_ascii_case(expected) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_script_with_attribute_order_and_case_variants() {
        let page =
            r#"<SCRIPT data-name="type=not-json" TYPE='application/ld+json'>{"x":1}</SCRIPT>"#;
        assert_eq!(json_ld_scripts(page).unwrap(), vec![r#"{"x":1}"#]);
        let page =
            r#"<script type="text/plain" data-name='type="application/ld+json"'>fake</script>"#;
        assert!(json_ld_scripts(page).unwrap().is_empty());
        let page = r#"<script type="text/plain" type="application/ld+json">fake</script>"#;
        assert!(json_ld_scripts(page).unwrap().is_empty());
    }

    #[test]
    fn region_does_not_match_fake_or_duplicate_ids() {
        let page =
            r#"<template><div id="Info">fake</div></template><DIV ID='Info'><div>real</div></DIV>"#;
        let region = unique_region(page, "div", |tag| tag.attr("id") == Some("Info"));
        assert_eq!(region.unwrap(), Some("<div>real</div>"));
        let page = r#"<div id="Info">one<div id="Info">two</div></div>"#;
        assert_eq!(
            unique_region(page, "div", |tag| tag.attr("id") == Some("Info")),
            Err(MetadataError::AmbiguousCard)
        );
    }
}
