//! Changelog rendering for managed Modrinth packs.
//!
//! This is a small markdown/HTML subset rather than rune-kit's optional
//! Markdown component because prism-ui does not enable that dependency feature.
//! Links remain real keyboard-accessible Rune text links.

use crate::instance_window::InstanceWin;
use crate::ui::Palette;
use rune::tok::type_;
use rune::{col, rich, Color, El, Link, Span};
use std::borrow::Cow;

pub(crate) fn changelog_markdown(text: &str) -> Cow<'_, str> {
    let is_item = |line: &str| {
        let line = line.trim_end();
        line.starts_with("<li>") && line.ends_with("</li>")
    };
    if !text.lines().any(is_item) {
        return Cow::Borrowed(text);
    }

    let mut markdown = String::with_capacity(text.len());
    let mut lines = text.split_inclusive('\n').peekable();
    let mut block_start = true;
    while let Some(line) = lines.next() {
        if block_start && is_item(line) {
            markdown.push_str("<ul>\n");
            markdown.push_str(line.trim_end());
            markdown.push('\n');
            while lines.peek().is_some_and(|line| is_item(line)) {
                markdown.push_str(lines.next().unwrap().trim_end());
                markdown.push('\n');
            }
            markdown.push_str("</ul>\n\n");
        } else {
            markdown.push_str(line);
        }
        block_start = line.trim().is_empty();
    }
    Cow::Owned(markdown)
}

pub(super) fn render_changelog(source: &str, p: &Palette) -> El {
    let source = changelog_markdown(source);
    let mut out = col().key("managed-pack-changelog-text").gap(5.0).w_full();
    for (line_index, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "<ul>" || trimmed == "</ul>" {
            continue;
        }

        let (kind, body) = if let Some(item) = html_list_item(trimmed) {
            (LineKind::Bullet, item)
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            (LineKind::Bullet, item)
        } else if let Some(level) = heading_level(trimmed) {
            (
                LineKind::Heading(level),
                trimmed.trim_start_matches('#').trim(),
            )
        } else {
            (LineKind::Body, trimmed)
        };

        let mut inline = inline_markup(body, p.accent);
        if kind == LineKind::Bullet {
            inline = inline.with_prefix("• ");
        }
        if matches!(kind, LineKind::Heading(_)) {
            let end = inline.text.len();
            if end > 0 {
                inline.spans.push(Span::new(0, end).bold());
            }
        }
        if inline.text.trim().is_empty() {
            continue;
        }

        let font = match kind {
            LineKind::Heading(1 | 2) => type_::SECTION,
            LineKind::Heading(_) => type_::LABEL,
            LineKind::Body | LineKind::Bullet => type_::BODY,
        };
        let color = match kind {
            LineKind::Heading(_) => p.accent_secondary,
            LineKind::Body => p.secondary_text,
            LineKind::Bullet => p.text,
        };
        let mut element = rich(inline.text, inline.spans)
            .key(format!("changelog-line-{line_index}"))
            .font(font)
            .color(color)
            .w_full()
            .selectable(true);
        if matches!(kind, LineKind::Heading(_)) {
            element = element.role("heading").level(2);
        }
        for link in inline.links {
            element = element.link(link);
        }
        out = out.child(element.on_link(|_s: &mut InstanceWin, url, tx| {
            let _ = tx.open_url(url);
        }));
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Body,
    Bullet,
    Heading(usize),
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    (level > 0 && line[level..].starts_with(' ')).then_some(level)
}

fn html_list_item(line: &str) -> Option<&str> {
    line.strip_prefix("<li>")?.strip_suffix("</li>")
}

struct InlineMarkup {
    text: String,
    spans: Vec<Span>,
    links: Vec<Link>,
}

impl InlineMarkup {
    fn with_prefix(mut self, prefix: &str) -> InlineMarkup {
        let offset = prefix.len() as u32;
        for span in &mut self.spans {
            span.start += offset;
            span.end += offset;
        }
        for link in &mut self.links {
            link.start += offset;
            link.end += offset;
        }
        self.text = format!("{}{}", prefix, self.text);
        self
    }
}

fn inline_markup(input: &str, accent: Color) -> InlineMarkup {
    inline_markup_at(input, accent, 0)
}

fn inline_markup_at(input: &str, accent: Color, depth: usize) -> InlineMarkup {
    let mut out = InlineMarkup {
        text: String::with_capacity(input.len()),
        spans: Vec::new(),
        links: Vec::new(),
    };
    let mut index = 0;
    while index < input.len() {
        let rest = &input[index..];
        if depth < 8 {
            if let Some((url, label, consumed)) = html_anchor(rest) {
                push_link(&mut out, label, url, accent, depth);
                index += consumed;
                continue;
            }
            if let Some((label, url, consumed)) = markdown_link(rest) {
                push_link(&mut out, label, url, accent, depth);
                index += consumed;
                continue;
            }
            if let Some((inner, consumed)) = marked_span(rest, "**") {
                push_marked(&mut out, inner, accent, depth, Mark::Bold);
                index += consumed;
                continue;
            }
            if let Some((inner, consumed)) = marked_span(rest, "__") {
                push_marked(&mut out, inner, accent, depth, Mark::Bold);
                index += consumed;
                continue;
            }
            if let Some((inner, consumed)) = marked_span(rest, "*") {
                push_marked(&mut out, inner, accent, depth, Mark::Italic);
                index += consumed;
                continue;
            }
            if let Some((inner, consumed)) = marked_span(rest, "_") {
                push_marked(&mut out, inner, accent, depth, Mark::Italic);
                index += consumed;
                continue;
            }
            if let Some((inner, consumed)) = marked_span(rest, "`") {
                push_marked(&mut out, inner, accent, depth, Mark::Code);
                index += consumed;
                continue;
            }
        }
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                index += end + 1;
                continue;
            }
        }
        if rest.starts_with('&') {
            if let Some((decoded, consumed)) = html_entity(rest) {
                out.text.push_str(decoded);
                index += consumed;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        out.text.push(ch);
        index += ch.len_utf8();
    }
    out
}

#[derive(Clone, Copy)]
enum Mark {
    Bold,
    Italic,
    Code,
}

fn push_link(out: &mut InlineMarkup, label: &str, url: &str, accent: Color, depth: usize) {
    let start = out.text.len();
    append_nested(out, label, accent, depth + 1);
    let end = out.text.len();
    if end == start {
        return;
    }
    let url = decode_entities(url);
    out.spans
        .push(Span::new(start, end).color(accent).underline(accent));
    out.links.push(Link::new(start..end, url.clone()).href(url));
}

fn push_marked(out: &mut InlineMarkup, inner: &str, accent: Color, depth: usize, mark: Mark) {
    let start = out.text.len();
    append_nested(out, inner, accent, depth + 1);
    let end = out.text.len();
    if end == start {
        return;
    }
    let span = Span::new(start, end);
    out.spans.push(match mark {
        Mark::Bold => span.bold(),
        Mark::Italic => span.italic(),
        Mark::Code => span.mono(),
    });
}

fn append_nested(out: &mut InlineMarkup, input: &str, accent: Color, depth: usize) {
    let offset = out.text.len() as u32;
    let nested = inline_markup_at(input, accent, depth);
    out.text.push_str(&nested.text);
    out.spans.extend(nested.spans.into_iter().map(|mut span| {
        span.start += offset;
        span.end += offset;
        span
    }));
    out.links.extend(nested.links.into_iter().map(|mut link| {
        link.start += offset;
        link.end += offset;
        link
    }));
}

fn markdown_link(rest: &str) -> Option<(&str, &str, usize)> {
    if !rest.starts_with('[') {
        return None;
    }
    let close = rest.find("](")?;
    let label = &rest[1..close];
    let after = &rest[close + 2..];
    let end = after.find(')')?;
    let url = &after[..end];
    (!url.is_empty()).then_some((label, url, close + 2 + end + 1))
}

fn html_anchor(rest: &str) -> Option<(&str, &str, usize)> {
    if !rest.starts_with("<a") {
        return None;
    }
    let open_end = rest.find('>')?;
    let url = attribute_value(&rest[..open_end], "href")?;
    let after = &rest[open_end + 1..];
    let close = after.find("</a>")?;
    let label = &after[..close];
    Some((url, label, open_end + 1 + close + 4))
}

fn attribute_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let start = lower.find(name)? + name.len();
    let mut rest = tag[start..].trim_start();
    rest = rest.strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

fn marked_span<'a>(rest: &'a str, marker: &str) -> Option<(&'a str, usize)> {
    if !rest.starts_with(marker) {
        return None;
    }
    let inner_start = marker.len();
    let end = rest[inner_start..].find(marker)?;
    if end == 0 {
        return None;
    }
    Some((
        &rest[inner_start..inner_start + end],
        inner_start + end + marker.len(),
    ))
}

fn html_entity(rest: &str) -> Option<(&'static str, usize)> {
    for (entity, decoded) in [
        ("&amp;", "&"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&nbsp;", " "),
    ] {
        if rest.starts_with(entity) {
            return Some((decoded, entity.len()));
        }
    }
    None
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with('&') {
            if let Some((decoded, consumed)) = html_entity(rest) {
                out.push_str(decoded);
                index += consumed;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::changelog_markdown;

    #[test]
    fn groups_bare_html_items_for_the_markdown_renderer() {
        let source = "Updated to 1.20.4\n\nAdded:\n\n<li><a href=\"https://modrinth.com/mod/example\">Example &amp; Friends</a></li>\n<li>Another mod</li>\n\n**Notes**";
        let rendered = changelog_markdown(source);
        assert!(rendered.contains("<ul>\n<li><a href="));
        assert!(rendered.contains("<li>Another mod</li>\n</ul>\n\n"));
        assert!(rendered.ends_with("**Notes**"));
    }

    #[test]
    fn leaves_markdown_and_wrapped_html_lists_intact() {
        let source = "## Changes\n\n- First\n\n<ul>\n<li>Second</li>\n</ul>";
        assert_eq!(changelog_markdown(source), source);
    }
}
