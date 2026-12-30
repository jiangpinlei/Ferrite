//! XML / HTML formatting and minification.
//!
//! The parser is intentionally lenient: void HTML elements (`br`, `img`, …)
//! need no closing tag, raw-text elements (`script`, `style`, `textarea`,
//! `pre`) keep their body verbatim, and a stray closing tag is preserved as
//! text. Formatting never rewrites tag names, attributes or attribute order.

use super::{FormatError, FormatOptions};

/// Elements whose content is kept verbatim (never re-indented or collapsed).
const RAW_TEXT_ELEMENTS: &[&str] = &["script", "style", "textarea", "pre"];

/// HTML elements that never have a closing tag.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements treated as inline when minifying text nodes.
const INLINE_ELEMENTS: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "button", "cite", "code", "data", "del", "dfn", "em", "i",
    "img", "input", "ins", "kbd", "label", "mark", "q", "rp", "rt", "ruby", "s", "samp", "select",
    "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr",
];

/// Formats XML or HTML markup with one element per line.
///
/// Elements containing only text stay on a single line
/// (`<p>Hello</p>`), elements with child elements or comments are expanded,
/// and elements mixing text with inline markup keep their content inline so
/// rendered whitespace does not change.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] for unterminated comments, tags or raw-text
/// elements.
pub fn format_markup(text: &str, options: &FormatOptions<'_>) -> Result<String, FormatError> {
    let nodes = parse_markup(text)?;
    let mut writer = Writer {
        lines: Vec::new(),
        unit: options.indent_unit(),
    };
    write_nodes(&nodes, 0, &mut writer);
    Ok(writer.lines.join(options.eol))
}

/// Minifies XML or HTML markup.
///
/// Comments (except conditional comments starting with `<!--[if`) are
/// removed, whitespace runs in text nodes collapse to a single space, and
/// whitespace-only text between block-level tags is dropped. Raw-text
/// elements (`script`, `style`, `textarea`, `pre`) keep their content
/// verbatim.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] for unterminated comments, tags or raw-text
/// elements.
pub fn minify_markup(text: &str, _eol: &str) -> Result<String, FormatError> {
    let nodes = parse_markup(text)?;
    let mut out = String::with_capacity(text.len());
    minify_nodes(&nodes, &mut out, None);
    Ok(out)
}

// ----------------------------------------------------------------------
// Syntax tree and parser
// ----------------------------------------------------------------------

#[derive(Debug)]
enum MNode {
    Element(Element),
    Text(String),
    Comment(String),
    CData(String),
    Declaration(String),
    /// A stray closing tag kept verbatim.
    Raw(String),
}

#[derive(Debug)]
struct Element {
    /// Lowercased tag name used for matching.
    name: String,
    /// Raw opening tag.
    open: String,
    /// Raw closing tag when present.
    close: Option<String>,
    children: Vec<MNode>,
    /// Verbatim content of raw-text elements.
    raw_body: Option<String>,
}

fn syntax_at(text: &str, offset: usize, message: impl Into<String>) -> FormatError {
    let offset = offset.min(text.len());
    let mut line = 1usize;
    let mut line_start = 0usize;
    for (index, ch) in text.char_indices() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            line_start = index + 1;
        }
    }
    let column = text
        .get(line_start..offset)
        .map_or(1, |slice| slice.chars().count().saturating_add(1));
    FormatError::Syntax {
        line,
        column,
        message: message.into(),
    }
}

/// Finds the index of the `>` ending a tag, skipping quoted attribute values.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in rest.char_indices().skip(1) {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(index),
            None => {}
        }
    }
    None
}

fn tag_name(raw: &str) -> String {
    let body = raw
        .trim_start_matches("</")
        .trim_start_matches('<')
        .trim_start();
    let end = body
        .char_indices()
        .find(|(_, ch)| !(ch.is_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.')))
        .map_or(body.len(), |(index, _)| index);
    body[..end].to_ascii_lowercase()
}

/// Finds `</name` (case-insensitive) after `from`, returning
/// `(close_start, close_end)`.
fn find_closing_tag(text: &str, from: usize, lower_name: &str) -> Option<(usize, usize)> {
    let haystack = text.get(from..)?;
    let lower = haystack.to_ascii_lowercase();
    let needle = format!("</{lower_name}");
    let mut search = 0usize;
    while let Some(found) = lower.get(search..)?.find(&needle) {
        let start = search.saturating_add(found);
        let after = start.saturating_add(needle.len());
        let boundary = lower
            .get(after..)
            .and_then(|tail| tail.chars().next())
            .map_or(true, |ch| ch == '>' || ch.is_whitespace());
        if boundary {
            let rest = &haystack[start..];
            let end = tag_end(rest)?;
            return Some((from + start, from + start + end));
        }
        search = after;
    }
    None
}

fn push_node(root: &mut Vec<MNode>, stack: &mut [Element], node: MNode) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None => root.push(node),
    }
}

fn push_text(root: &mut Vec<MNode>, stack: &mut [Element], text: &str) {
    if !text.is_empty() {
        push_node(root, stack, MNode::Text(text.to_owned()));
    }
}

fn parse_markup(text: &str) -> Result<Vec<MNode>, FormatError> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut root: Vec<MNode> = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut pos = 0usize;
    let mut text_start = 0usize;
    while pos < len {
        if bytes.get(pos) != Some(&b'<') {
            pos += 1;
            continue;
        }
        let rest = &text[pos..];
        if let Some(after_open) = rest.strip_prefix("<!--") {
            push_text(&mut root, &mut stack, &text[text_start..pos]);
            let Some(offset) = after_open.find("-->") else {
                return Err(syntax_at(text, pos, "注释未闭合（缺少 -->）"));
            };
            let end = pos + 4 + offset + 3;
            push_node(
                &mut root,
                &mut stack,
                MNode::Comment(text[pos..end].to_owned()),
            );
            pos = end;
            text_start = pos;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            push_text(&mut root, &mut stack, &text[text_start..pos]);
            let Some(offset) = rest.find("]]>") else {
                return Err(syntax_at(text, pos, "CDATA 段未闭合（缺少 ]]>）"));
            };
            let end = pos + offset + 3;
            push_node(
                &mut root,
                &mut stack,
                MNode::CData(text[pos..end].to_owned()),
            );
            pos = end;
            text_start = pos;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            push_text(&mut root, &mut stack, &text[text_start..pos]);
            let Some(end_offset) = rest.find('>') else {
                return Err(syntax_at(text, pos, "声明未闭合（缺少 '>'）"));
            };
            let end = pos + end_offset + 1;
            push_node(
                &mut root,
                &mut stack,
                MNode::Declaration(text[pos..end].to_owned()),
            );
            pos = end;
            text_start = pos;
            continue;
        }
        if rest.starts_with("</") {
            push_text(&mut root, &mut stack, &text[text_start..pos]);
            let Some(end_offset) = tag_end(rest) else {
                return Err(syntax_at(text, pos, "结束标签未闭合（缺少 '>'）"));
            };
            let end = pos + end_offset + 1;
            let raw = &text[pos..end];
            let name = tag_name(raw);
            match stack.iter().rposition(|element| element.name == name) {
                Some(index) => {
                    while stack.len() > index.saturating_add(1) {
                        if let Some(element) = stack.pop() {
                            push_node(&mut root, &mut stack, MNode::Element(element));
                        }
                    }
                    if let Some(mut element) = stack.pop() {
                        element.close = Some(raw.to_owned());
                        push_node(&mut root, &mut stack, MNode::Element(element));
                    }
                }
                None => push_node(&mut root, &mut stack, MNode::Raw(raw.to_owned())),
            }
            pos = end;
            text_start = pos;
            continue;
        }
        let starts_tag = rest
            .get(1..)
            .and_then(|tail| tail.chars().next())
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_');
        if !starts_tag {
            pos += 1;
            continue;
        }
        let Some(end_offset) = tag_end(rest) else {
            return Err(syntax_at(text, pos, "起始标签未闭合（缺少 '>'）"));
        };
        push_text(&mut root, &mut stack, &text[text_start..pos]);
        let end = pos + end_offset + 1;
        let raw = &text[pos..end];
        let name = tag_name(raw);
        let self_closing = raw.trim_end().ends_with("/>");
        let is_void = VOID_ELEMENTS.contains(&name.as_str());
        let content_start = end;
        if !self_closing && !is_void && RAW_TEXT_ELEMENTS.contains(&name.as_str()) {
            let Some((close_start, close_end)) = find_closing_tag(text, content_start, &name)
            else {
                return Err(syntax_at(
                    text,
                    pos,
                    format!("<{name}> 未闭合（缺少结束标签）"),
                ));
            };
            let element = Element {
                name,
                open: raw.to_owned(),
                close: Some(text[close_start..=close_end].to_owned()),
                children: Vec::new(),
                raw_body: Some(text[content_start..close_start].to_owned()),
            };
            push_node(&mut root, &mut stack, MNode::Element(element));
            pos = close_end.saturating_add(1);
            text_start = pos;
            continue;
        }
        let element = Element {
            name,
            open: raw.to_owned(),
            close: None,
            children: Vec::new(),
            raw_body: None,
        };
        if self_closing || is_void {
            push_node(&mut root, &mut stack, MNode::Element(element));
        } else {
            stack.push(element);
        }
        pos = end;
        text_start = pos;
    }
    push_text(&mut root, &mut stack, &text[text_start..]);
    while let Some(element) = stack.pop() {
        push_node(&mut root, &mut stack, MNode::Element(element));
    }
    Ok(root)
}

// ----------------------------------------------------------------------
// Formatting
// ----------------------------------------------------------------------

struct Writer {
    lines: Vec<String>,
    unit: String,
}

impl Writer {
    fn line(&mut self, level: usize, text: &str) {
        let mut line = String::with_capacity(self.unit.len().saturating_mul(level) + text.len());
        for _ in 0..level {
            line.push_str(&self.unit);
        }
        line.push_str(text);
        self.lines.push(line);
    }

    fn raw_line(&mut self, text: &str) {
        self.lines.push(text.to_owned());
    }
}

/// Collapses whitespace outside quoted attribute values in a tag.
fn normalize_tag(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut quote: Option<char> = None;
    let mut pending_space = false;
    for ch in raw.chars() {
        match quote {
            Some(open) => {
                out.push(ch);
                if ch == open {
                    quote = None;
                }
            }
            None if ch == '"' || ch == '\'' => {
                if pending_space && !out.ends_with('<') && !out.ends_with("</") {
                    out.push(' ');
                }
                pending_space = false;
                quote = Some(ch);
                out.push(ch);
            }
            None if ch.is_whitespace() => pending_space = true,
            None => {
                if pending_space && !out.ends_with('<') && !out.ends_with("</") {
                    out.push(' ');
                }
                pending_space = false;
                out.push(ch);
            }
        }
    }
    out
}

fn write_nodes(nodes: &[MNode], level: usize, writer: &mut Writer) {
    for node in nodes {
        write_node(node, level, writer);
    }
}

fn write_raw_lines(raw: &str, level: usize, writer: &mut Writer) {
    let mut lines = raw.lines();
    if let Some(first) = lines.next() {
        writer.line(level, first.trim_end());
    }
    for line in lines {
        writer.raw_line(line.trim_end());
    }
}

fn write_node(node: &MNode, level: usize, writer: &mut Writer) {
    match node {
        MNode::Text(raw) => {
            for line in raw.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    writer.line(level, trimmed);
                }
            }
        }
        MNode::Comment(raw) | MNode::Declaration(raw) => write_raw_lines(raw, level, writer),
        MNode::CData(raw) => {
            let mut lines = raw.lines();
            if let Some(first) = lines.next() {
                writer.line(level, first.trim_end());
            }
            for line in lines {
                writer.raw_line(line.trim_end());
            }
        }
        MNode::Raw(raw) => {
            for line in raw.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    writer.line(level, trimmed);
                }
            }
        }
        MNode::Element(element) => write_element(element, level, writer),
    }
}

fn write_element(element: &Element, level: usize, writer: &mut Writer) {
    let open = normalize_tag(&element.open);
    let close = element
        .close
        .as_deref()
        .map(normalize_tag)
        .unwrap_or_default();
    if let Some(body) = &element.raw_body {
        writer.line(level, &open);
        for line in body.lines() {
            writer.raw_line(line.strip_suffix('\r').unwrap_or(line));
        }
        if !close.is_empty() {
            writer.line(level, &close);
        }
        return;
    }
    if element.children.is_empty() {
        writer.line(level, &format!("{open}{close}"));
        return;
    }
    let has_text = element
        .children
        .iter()
        .any(|child| matches!(child, MNode::Text(text) if !text.trim().is_empty()));
    let has_markup = element
        .children
        .iter()
        .any(|child| !matches!(child, MNode::Text(_)));
    if has_markup && !has_text {
        writer.line(level, &open);
        write_nodes(&element.children, level.saturating_add(1), writer);
        if !close.is_empty() {
            writer.line(level, &close);
        }
        return;
    }
    let mut inner = String::new();
    inline_children(&element.children, &mut inner);
    writer.line(level, &format!("{open}{}{close}", inner.trim()));
}

fn collapse_ws(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_ws = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

fn inline_children(nodes: &[MNode], out: &mut String) {
    for node in nodes {
        match node {
            MNode::Text(raw) => out.push_str(&collapse_ws(raw)),
            MNode::Comment(raw) | MNode::CData(raw) | MNode::Declaration(raw) | MNode::Raw(raw) => {
                out.push_str(raw);
            }
            MNode::Element(element) => {
                out.push_str(&normalize_tag(&element.open));
                if let Some(body) = &element.raw_body {
                    out.push_str(body);
                } else {
                    inline_children(&element.children, out);
                }
                if let Some(close) = &element.close {
                    out.push_str(&normalize_tag(close));
                }
            }
        }
    }
}

// ----------------------------------------------------------------------
// Minification
// ----------------------------------------------------------------------

fn is_inline_element(parent: Option<&str>) -> bool {
    parent.is_some_and(|name| INLINE_ELEMENTS.contains(&name))
}

fn is_inline_node(node: &MNode) -> bool {
    matches!(node, MNode::Element(element) if INLINE_ELEMENTS.contains(&element.name.as_str()))
}

fn minify_nodes(nodes: &[MNode], out: &mut String, parent: Option<&str>) {
    let block_parent = !is_inline_element(parent);
    let last_index = nodes.len().saturating_sub(1);
    for (index, node) in nodes.iter().enumerate() {
        match node {
            MNode::Text(raw) => {
                let mut collapsed = collapse_ws(raw);
                if block_parent {
                    if index == 0 {
                        collapsed = collapsed.trim_start().to_owned();
                    }
                    if index == last_index {
                        collapsed = collapsed.trim_end().to_owned();
                    }
                }
                if collapsed.trim().is_empty() {
                    // Keep a single separating space between inline siblings
                    // even when the parent is a block element.
                    let keep_between = index > 0
                        && index < last_index
                        && (!block_parent
                            || (nodes
                                .get(index.saturating_sub(1))
                                .is_some_and(is_inline_node)
                                && nodes
                                    .get(index.saturating_add(1))
                                    .is_some_and(is_inline_node)));
                    if keep_between {
                        out.push(' ');
                    }
                } else {
                    out.push_str(&collapsed);
                }
            }
            MNode::Comment(raw) => {
                if raw.starts_with("<!--[if") {
                    out.push_str(raw);
                }
            }
            MNode::CData(raw) | MNode::Declaration(raw) | MNode::Raw(raw) => out.push_str(raw),
            MNode::Element(element) => {
                out.push_str(&normalize_tag(&element.open));
                if let Some(body) = &element.raw_body {
                    out.push_str(body);
                } else {
                    minify_nodes(&element.children, out, Some(&element.name));
                }
                if let Some(close) = &element.close {
                    out.push_str(&normalize_tag(close));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spaces() -> FormatOptions<'static> {
        FormatOptions {
            indent_width: 2,
            indent_with_tabs: false,
            eol: "\n",
        }
    }

    #[test]
    fn formats_nested_xml_with_self_closing_tags_and_comments() {
        let input = r#"<root><item id="1">text</item><empty/><!-- note --></root>"#;
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(
            formatted,
            "<root>\n  <item id=\"1\">text</item>\n  <empty/>\n  <!-- note -->\n</root>"
        );
    }

    #[test]
    fn formats_html_document_with_doctype_and_void_elements() {
        let input = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Demo</title></head><body><p>Hello <b>world</b>!</p><br><img src=\"a.png\"></body></html>";
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(
            formatted,
            "<!DOCTYPE html>\n<html>\n  <head>\n    <meta charset=\"utf-8\">\n    <title>Demo</title>\n  </head>\n  <body>\n    <p>Hello <b>world</b>!</p>\n    <br>\n    <img src=\"a.png\">\n  </body>\n</html>"
        );
    }

    #[test]
    fn keeps_raw_text_elements_verbatim() {
        let input =
            "<div><script>if (a < b) { x(); }</script><pre>  keep  spaces\nline 2</pre></div>";
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(
            formatted,
            "<div>\n  <script>\nif (a < b) { x(); }\n  </script>\n  <pre>\n  keep  spaces\nline 2\n  </pre>\n</div>"
        );
    }

    #[test]
    fn mixed_inline_content_stays_on_one_line() {
        let input = "<p>\n  Hello <b>world</b> !\n</p>";
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(formatted, "<p>Hello <b>world</b> !</p>");
    }

    #[test]
    fn normalizes_multiline_opening_tags() {
        let input = "<div\n   class=\"a b\"\n   id=\"x\">text</div>";
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(formatted, "<div class=\"a b\" id=\"x\">text</div>");
    }

    #[test]
    fn minify_removes_comments_and_block_whitespace_but_keeps_inline_spaces() {
        let input = "<div>\n  <p>Hello <b>world</b> <i>again</i></p>\n  <!-- note -->\n  <pre>keep  spaces</pre>\n  <span>a</span> <span>b</span>\n</div>";
        let minified = minify_markup(input, "\n").expect("minify");
        assert_eq!(
            minified,
            "<div><p>Hello <b>world</b> <i>again</i></p><pre>keep  spaces</pre><span>a</span> <span>b</span></div>"
        );
    }

    #[test]
    fn keeps_conditional_comments_when_minifying() {
        let input = "<!--[if IE]><p>old</p><![endif]--><div>x</div>";
        let minified = minify_markup(input, "\n").expect("minify");
        assert!(minified.starts_with("<!--[if IE]>"), "{minified}");
        assert!(minified.ends_with("<div>x</div>"), "{minified}");
    }

    #[test]
    fn reports_unterminated_constructs() {
        let comment = format_markup("<div><!-- oops</div>", &spaces()).expect_err("must fail");
        assert!(comment.to_string().contains("注释未闭合"), "{comment}");
        let script =
            format_markup("<div><script>let x = 1;</div>", &spaces()).expect_err("must fail");
        assert!(script.to_string().contains("<script> 未闭合"), "{script}");
        let tag = format_markup("<div class=\"x\"", &spaces()).expect_err("must fail");
        assert!(tag.to_string().contains("起始标签未闭合"), "{tag}");
    }

    #[test]
    fn preserves_unknown_and_stray_close_tags() {
        let input = "<root><a>x</a></b></root>";
        let formatted = format_markup(input, &spaces()).expect("format");
        assert_eq!(formatted, "<root>\n  <a>x</a>\n  </b>\n</root>");
    }
}
