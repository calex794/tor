//! Restricted, server-side Markdown for reader text. No raw HTML is trusted.
#![forbid(unsafe_code)]
use std::fmt::Write;

/// A single tokenizer emits either the historical HTML or visible prose.
/// Markup writes are ignored in visible mode; only actual text segments,
/// spaces between joined lines, and explicit block boundaries contribute.
struct RenderOutput<'a> {
    text: String,
    visible: bool,
    encoder: Option<&'a dyn Fn(char) -> Option<char>>,
    error: Option<ProtectedRenderError>,
}

/// Protected rendering never falls back to delivering unencoded prose.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtectedRenderError {
    SourceTooLong,
    UnsupportedCodepoint(u32),
    InvalidMapping,
}

impl RenderOutput<'_> {
    fn encoded_segment(&mut self, text: &str) {
        let Some(encode) = self.encoder else {
            return;
        };
        for ch in text.chars() {
            if ch.is_whitespace() && (!ch.is_control() || matches!(ch, '\t' | '\n' | '\r')) {
                self.text.push(ch);
                continue;
            }
            match encode(ch) {
                Some(encoded) if ('\u{e000}'..='\u{f8ff}').contains(&encoded) => {
                    self.text.push(encoded);
                }
                Some(_) => {
                    self.error = Some(ProtectedRenderError::InvalidMapping);
                    return;
                }
                None => {
                    self.error = Some(ProtectedRenderError::UnsupportedCodepoint(ch as u32));
                    return;
                }
            }
        }
    }

    fn push_str(&mut self, markup: &str) {
        if !self.visible {
            self.text.push_str(markup);
        }
    }

    fn push(&mut self, whitespace: char) {
        self.text.push(whitespace);
    }

    fn end_block(&mut self) {
        if self.visible && !self.text.is_empty() && !self.text.ends_with("\n\n") {
            self.text.push_str("\n\n");
        }
    }
}

impl Write for RenderOutput<'_> {
    fn write_str(&mut self, markup: &str) -> std::fmt::Result {
        self.push_str(markup);
        Ok(())
    }
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// At most 50,000 Unicode scalar values per public reader response.
pub const MAX_READER_CHARS: usize = 50_000;

/// A boundary is checked before HTML expansion. Legacy data is never truncated.
pub fn valid_reader_length(source: &str) -> bool {
    source.chars().take(MAX_READER_CHARS + 1).count() <= MAX_READER_CHARS
}

/// One linear pass over UTF-8 replaces repeated O(n^2) prefix decoding.
/// Only UTF-8 character boundaries are used as positions.
fn utf16_offsets(source: &str) -> Vec<usize> {
    let mut result = vec![0; source.len() + 1];
    let mut count = 0;
    for (byte_index, ch) in source.char_indices() {
        result[byte_index] = count;
        count += ch.len_utf16();
    }
    result[source.len()] = count;
    result
}

/// Every visible source segment retains its original UTF-16 offset inside a
/// reading block. The reader can restore older bookmarks after formatting.
fn text_segment(
    offsets: &[usize],
    out: &mut RenderOutput<'_>,
    _block: &str,
    byte_start: usize,
    text: &str,
) {
    if text.is_empty() {
        return;
    }
    if out.visible {
        out.text.push_str(text);
        return;
    }
    let start = offsets[byte_start];
    if out.encoder.is_some() {
        if out.error.is_none() {
            write!(out.text, "<span data-md-start=\"{start}\">").expect("String formatting");
            out.encoded_segment(text);
            out.text.push_str("</span>");
        }
        return;
    }
    write!(
        out.text,
        "<span data-md-start=\"{start}\">{}</span>",
        escape_html(text)
    )
    .expect("writing into String");
}

fn safe_link(url: &str) -> bool {
    if url.is_empty()
        || url.len() > 2048
        || url.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '<' | '>' | '"' | '\'' | '\\' | '{' | '}' | '\u{60}')
        })
    {
        return false;
    }
    if let Some(host_path) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        let host = host_path.split(['/', '?', '#']).next().unwrap_or("");
        return !host.is_empty() && !host.starts_with('.') && !host.contains('@');
    }
    (url.starts_with('/') && !url.starts_with("//")) || url.starts_with('#')
}

/// Avoid quadratic searches in malformed user Markdown, even for 50K text.
fn short_prefix(text: &str) -> &str {
    let mut len = text.len().min(2048);
    while !text.is_char_boundary(len) {
        len -= 1;
    }
    &text[..len]
}

/// Limited depth and no raw HTML keep the parser bounded and non-executable.
fn inline(
    offsets: &[usize],
    out: &mut RenderOutput<'_>,
    block: &str,
    line: &str,
    base: usize,
    depth: u8,
) {
    let mut i = 0;
    let mut plain = 0;
    while i < line.len() {
        let rest = &line[i..];
        let candidate = short_prefix(rest);
        if depth < 6 {
            // Links are explicit and protocol restricted. Images are not parsed.
            if rest.starts_with('[') && (i == 0 || !line[..i].ends_with('!')) {
                if let Some(label_end) = candidate.find("](") {
                    if let Some(end) = candidate[label_end + 2..].find(')') {
                        let label = &rest[1..label_end];
                        let href = &rest[label_end + 2..label_end + 2 + end];
                        if !label.is_empty() && safe_link(href) {
                            text_segment(offsets, out, block, base + plain, &line[plain..i]);
                            // A link destination is an uncontrolled plaintext side channel.
                            // Protected output retains the label and its source offsets only.
                            if out.encoder.is_none() {
                                write!(
                                    out,
                                    "<a href=\"{}\" rel=\"nofollow noopener noreferrer\">",
                                    escape_html(href)
                                )
                                .expect("writing into String");
                            }
                            inline(offsets, out, block, label, base + i + 1, depth + 1);
                            if out.encoder.is_none() {
                                out.push_str("</a>");
                            }
                            i += label_end + 3 + end;
                            plain = i;
                            continue;
                        }
                    }
                }
            }
            // Inline code is literal; nested markup is never interpreted here.
            if rest.starts_with('\u{60}') {
                if let Some(end) = candidate[1..].find('\u{60}') {
                    text_segment(offsets, out, block, base + plain, &line[plain..i]);
                    out.push_str("<code>");
                    text_segment(offsets, out, block, base + i + 1, &rest[1..1 + end]);
                    out.push_str("</code>");
                    i += end + 2;
                    plain = i;
                    continue;
                }
            }
            let mut consumed = false;
            for (marker, tag) in [("**", "strong"), ("__", "strong"), ("*", "em"), ("_", "em")] {
                // Markdown underscores inside ordinary words are not formatting.
                if marker.starts_with('_')
                    && line[..i].chars().last().is_some_and(char::is_alphanumeric)
                {
                    continue;
                }
                if rest.starts_with(marker)
                    && !(marker.len() == 1 && rest.starts_with(&marker.repeat(2)))
                {
                    if let Some(end) = candidate[marker.len()..].find(marker) {
                        if end > 0 {
                            text_segment(offsets, out, block, base + plain, &line[plain..i]);
                            write!(out, "<{tag}>").expect("writing into String");
                            inline(
                                offsets,
                                out,
                                block,
                                &rest[marker.len()..marker.len() + end],
                                base + i + marker.len(),
                                depth + 1,
                            );
                            write!(out, "</{tag}>").expect("writing into String");
                            i += marker.len() * 2 + end;
                            plain = i;
                            consumed = true;
                            break;
                        }
                    }
                }
            }
            if consumed {
                continue;
            }
        }
        i += rest.chars().next().expect("inside UTF-8 string").len_utf8();
    }
    text_segment(offsets, out, block, base + plain, &line[plain..]);
}

fn list_prefix(line: &str) -> Option<(&'static str, usize)> {
    if line.starts_with("- ") || line.starts_with("* ") || line.starts_with("+ ") {
        return Some(("ul", 2));
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && line[digits..].starts_with(". ") {
        return Some(("ol", digits + 2));
    }
    None
}

fn heading_prefix(line: &str) -> Option<(usize, usize)> {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&n) && line[n..].starts_with(' ') {
        Some((n, n + 1))
    } else {
        None
    }
}

fn special(line: &str) -> bool {
    heading_prefix(line).is_some()
        || list_prefix(line).is_some()
        || line.starts_with("> ")
        || line.starts_with("\u{60}\u{60}\u{60}")
}

/// Supports a small, documented subset: headings, paragraphs, emphasis,
/// inline code, lists, quotations, fenced code and safe links.
/// Everything else (including raw HTML) is displayed as escaped text.
/// Render a published chapter using a fixed set of non-executable HTML tags.
/// Raw HTML, images, embedded CSS, scripts and unsafe URL schemes stay escaped.
pub fn render(source: &str) -> String {
    render_into(source, false, None).expect("plain rendering is infallible")
}

/// Render only after entitlement checks, with a matching private font profile.
/// No href values, raw source, or plaintext fallback are returned. This is a
/// display transformation, not an access grant, encryption or DRM.
pub fn render_protected(
    source: &str,
    encode: &dyn Fn(char) -> Option<char>,
) -> Result<String, ProtectedRenderError> {
    if !valid_reader_length(source) {
        return Err(ProtectedRenderError::SourceTooLong);
    }
    render_into(source, false, Some(encode))
}

/// Internal projection input; callers must enforce the existing source limit.
/// No link targets or generated attributes are emitted by this path.
pub(crate) fn visible_text(source: &str) -> String {
    let raw = render_into(source, true, None).expect("visible rendering is infallible");
    let mut normalized = String::with_capacity(raw.len());
    for block in raw.split("\n\n") {
        let mut words = block.split_whitespace();
        let Some(first) = words.next() else {
            continue;
        };
        if !normalized.is_empty() {
            normalized.push_str("\n\n");
        }
        normalized.push_str(first);
        for word in words {
            normalized.push(' ');
            normalized.push_str(word);
        }
    }
    normalized
}

fn render_into(
    source: &str,
    visible: bool,
    encoder: Option<&dyn Fn(char) -> Option<char>>,
) -> Result<String, ProtectedRenderError> {
    let offset_map = if visible {
        Vec::new()
    } else {
        utf16_offsets(source)
    };
    let offsets = offset_map.as_slice();
    let mut lines = Vec::new();
    let mut offset = 0;
    for part in source.split_inclusive('\n') {
        lines.push((offset, part.strip_suffix('\n').unwrap_or(part)));
        offset += part.len();
    }
    let mut out = RenderOutput {
        text: String::with_capacity(source.len() + 256),
        visible,
        encoder,
        error: None,
    };
    let mut i = 0;
    while i < lines.len() {
        let (base, line) = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if line.starts_with("\u{60}\u{60}\u{60}") {
            out.push_str("<pre><code>");
            i += 1;
            while i < lines.len() && !lines[i].1.starts_with("\u{60}\u{60}\u{60}") {
                let (line_start, raw) = lines[i];
                text_segment(offsets, &mut out, source, line_start, raw);
                if i + 1 < lines.len() {
                    out.push('\n');
                }
                i += 1;
            }
            out.push_str("</code></pre>");
            out.end_block();
            if i < lines.len() {
                i += 1;
            }
            continue;
        }
        if let Some((level, prefix)) = heading_prefix(line) {
            write!(out, "<h{level}>").expect("writing into String");
            inline(offsets, &mut out, source, &line[prefix..], base + prefix, 0);
            write!(out, "</h{level}>").expect("writing into String");
            out.end_block();
            i += 1;
            continue;
        }
        if let Some((tag, _)) = list_prefix(line) {
            write!(out, "<{tag}>").expect("writing into String");
            while i < lines.len() {
                let (pos, current) = lines[i];
                let Some((kind, prefix)) = list_prefix(current) else {
                    break;
                };
                if kind != tag {
                    break;
                }
                out.push_str("<li>");
                inline(
                    offsets,
                    &mut out,
                    source,
                    &current[prefix..],
                    pos + prefix,
                    0,
                );
                out.push_str("</li>");
                out.end_block();
                i += 1;
            }
            write!(out, "</{tag}>").expect("writing into String");
            continue;
        }
        if line.starts_with("> ") {
            out.push_str("<blockquote><p>");
            while i < lines.len() && lines[i].1.starts_with("> ") {
                if i > 0 && lines[i - 1].1.starts_with("> ") {
                    out.push(' ');
                }
                inline(
                    offsets,
                    &mut out,
                    source,
                    &lines[i].1[2..],
                    lines[i].0 + 2,
                    0,
                );
                i += 1;
            }
            out.push_str("</p></blockquote>");
            out.end_block();
            continue;
        }
        out.push_str("<p>");
        inline(offsets, &mut out, source, line, base, 0);
        i += 1;
        while i < lines.len() && !lines[i].1.trim().is_empty() && !special(lines[i].1) {
            out.push(' ');
            inline(offsets, &mut out, source, lines[i].1, lines[i].0, 0);
            i += 1;
        }
        out.push_str("</p>");
        out.end_block();
    }
    match out.error {
        Some(error) => Err(error),
        None => Ok(out.text),
    }
}
