//! Bounded extraction of explicitly typed JSON-LD scripts, not a general HTML DOM.
//! Deliberately rejects unsupported or malformed script framing instead of guessing metadata.
use super::MetadataError;

const MAX_SCRIPTS: usize = 64;
const MAX_JSON_BYTES: usize = 512 * 1024;

pub(super) fn json_ld_scripts(page: &str) -> Result<Vec<&str>, MetadataError> {
    let lower = page.to_ascii_lowercase();
    let mut offset = 0;
    let mut scripts = Vec::new();
    let mut template_depth = 0usize;
    while let Some(relative) = lower[offset..].find('<') {
        let start = offset + relative;
        if lower[start..].starts_with("<!--") {
            let end = lower[start + 4..]
                .find("-->")
                .ok_or(MetadataError::InvalidCard)?;
            offset = start + 4 + end + 3;
            continue;
        }
        let mut name_start = start + 1;
        let closing = lower.as_bytes().get(name_start) == Some(&b'/');
        if closing {
            name_start += 1;
        }
        let name_end = name_start
            + lower.as_bytes()[name_start..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(**b, b'-' | b':'))
                .count();
        if name_end == name_start {
            // Only declarations are tag-like in this branch.
            if matches!(lower.as_bytes().get(name_start), Some(b'!' | b'?')) {
                offset = tag_end(&lower, name_start)? + 1;
            } else {
                offset = start + 1;
            }
            continue;
        }
        if !lower.as_bytes()[name_start].is_ascii_alphabetic() {
            offset = start + 1;
            continue;
        }
        let name = &lower[name_start..name_end];
        let end = tag_end(&lower, name_end)?;
        offset = end + 1;
        if name == "template" {
            if closing {
                template_depth = template_depth.saturating_sub(1);
            } else {
                template_depth = template_depth
                    .checked_add(1)
                    .ok_or(MetadataError::InvalidCard)?;
            }
            continue;
        }
        if closing {
            continue;
        }
        if name == "plaintext" {
            break;
        }
        if !matches!(
            name,
            "script" | "style" | "textarea" | "title" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript"
        ) {
            continue;
        }
        let close = raw_end(&lower, name, offset)?;
        if name == "script"
            && template_depth == 0
            && is_json_ld(&lower[name_end..end])
        {
            if scripts.len() >= MAX_SCRIPTS || close - offset > MAX_JSON_BYTES {
                return Err(MetadataError::TooLarge);
            }
            scripts.push(&page[offset..close]);
        }
        offset = tag_end(&lower, close + 2 + name.len())? + 1;
    }
    Ok(scripts)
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

/// The caller passes only the ASCII-lowercased attribute region of an opening tag.
/// Quoted/unquoted attribute values are isolated; duplicate type attributes are refused.
fn is_json_ld(mut attrs: &str) -> bool {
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
            return false;
        }
        let name = &attrs[..name_end];
        attrs = attrs[name_end..].trim_start_matches(|c: char| c.is_ascii_whitespace());
        let value = if let Some(rest) = attrs.strip_prefix('=') {
            attrs = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if let Some(quote) = attrs.as_bytes().first().copied().filter(|b| matches!(b, b'\'' | b'"')) {
                let Some(end) = attrs[1..].find(char::from(quote)) else {
                    return false;
                };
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
        if name == "type" {
            if found.is_some() {
                return false;
            }
            found = Some(value == "application/ld+json");
        }
    }
    found == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_script_with_attribute_order_and_case_variants() {
        let page = r#"<SCRIPT data-name="type=not-json" TYPE='application/ld+json'>{"x":1}</SCRIPT>"#;
        assert_eq!(json_ld_scripts(page).unwrap(), vec![r#"{"x":1}"#]);
        let page = r#"<script type="text/plain" data-name='type="application/ld+json"'>fake</script>"#;
        assert!(json_ld_scripts(page).unwrap().is_empty());
        let page = r#"<script type="text/plain" type="application/ld+json">fake</script>"#;
        assert!(json_ld_scripts(page).unwrap().is_empty());
    }
}
