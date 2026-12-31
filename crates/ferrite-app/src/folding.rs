//! Code folding: region discovery, folded-line bookkeeping and visibility
//! queries used by the editor view.
//!
//! Regions are computed from the document text whenever the document revision
//! or display language changes. Folding is bounded by [`FOLD_LIMIT_BYTES`] so
//! very large files never pay for a full-document scan. Folded state is stored
//! as the set of folded start lines and survives edits by shifting with the
//! document's line count, mirroring how bookmarks are maintained.

use std::collections::BTreeSet;

use ferrite_core::Document;
use ferrite_syntax::{FoldStyle, Language};

/// Files larger than this many bytes do not compute folding regions.
pub(crate) const FOLD_LIMIT_BYTES: u64 = 32 * 1024 * 1024;

/// A foldable block spanning `start..=end` (zero-based document lines).
///
/// `start` is the line containing the opening token (or the parent line for
/// indentation folding). Folding hides lines `start + 1..=end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FoldRegion {
    /// Line that stays visible and carries the fold marker.
    pub(crate) start: usize,
    /// Last line hidden while the region is folded.
    pub(crate) end: usize,
}

/// Per-tab folding state.
#[derive(Debug, Default)]
pub(crate) struct FoldingState {
    regions: Vec<FoldRegion>,
    folded: BTreeSet<usize>,
    /// Merged hidden line ranges for the currently folded regions.
    hidden: Vec<FoldRegion>,
    revision: u64,
    line_count: usize,
    language_id: String,
    synced: bool,
}

impl FoldingState {
    /// Recomputes fold regions when `revision`, the document's line count or
    /// `language` changed since the last call.
    ///
    /// `edit_line` is the line of the last edit and is only consulted when the
    /// line count changed, to shift folded start lines with the edit.
    pub(crate) fn sync(
        &mut self,
        document: &Document,
        language: Option<&Language>,
        revision: u64,
        edit_line: Option<usize>,
        max_bytes: u64,
    ) {
        let language_id = language.map(|l| l.id().to_owned()).unwrap_or_default();
        let line_count = document.line_count();
        if self.synced
            && self.revision == revision
            && self.line_count == line_count
            && self.language_id == language_id
        {
            return;
        }
        let old_line_count = self.line_count;
        if self.language_id != language_id {
            self.folded.clear();
        } else if let Some(edit_line) = edit_line {
            if line_count != old_line_count && !self.folded.is_empty() {
                let last = line_count.saturating_sub(1);
                let old = std::mem::take(&mut self.folded);
                for start in old {
                    let shifted = if start > edit_line {
                        if line_count > old_line_count {
                            start.saturating_add(line_count - old_line_count)
                        } else {
                            start
                                .saturating_sub(old_line_count - line_count)
                                .max(edit_line)
                        }
                    } else {
                        start
                    };
                    self.folded.insert(shifted.min(last));
                }
            }
        }
        self.synced = true;
        self.revision = revision;
        self.line_count = line_count;
        self.language_id = language_id;
        self.regions.clear();

        let style = language
            .map(Language::fold_style)
            .unwrap_or(FoldStyle::None);
        if style != FoldStyle::None && (document.len() as u64) <= max_bytes {
            // Pristine mapped files expose their bytes directly, so folding
            // never needs a whole-document String copy. Paged large files are
            // skipped by the byte limit above.
            if let Some(bytes) = document.contiguous_bytes() {
                if let Ok(text) = std::str::from_utf8(bytes) {
                    self.regions = compute_regions(text, style, language);
                }
            } else if let Ok(text) = document.text() {
                self.regions = compute_regions(&text, style, language);
            }
        }
        self.folded.retain(|start| {
            self.regions
                .binary_search_by_key(start, |r| r.start)
                .is_ok()
        });
        self.rebuild_hidden();
    }

    fn rebuild_hidden(&mut self) {
        let mut hidden: Vec<FoldRegion> = self
            .folded
            .iter()
            .filter_map(|start| {
                self.regions
                    .binary_search_by_key(start, |r| r.start)
                    .ok()
                    .map(|index| self.regions[index])
            })
            .filter(|region| region.end > region.start)
            .map(|region| FoldRegion {
                start: region.start.saturating_add(1),
                end: region.end,
            })
            .collect();
        hidden.sort_by_key(|region| region.start);
        let mut merged: Vec<FoldRegion> = Vec::with_capacity(hidden.len());
        for region in hidden {
            match merged.last_mut() {
                Some(last) if region.start <= last.end.saturating_add(1) => {
                    last.end = last.end.max(region.end);
                }
                _ => merged.push(region),
            }
        }
        self.hidden = merged;
    }

    /// Returns the foldable region starting on `line`, if any.
    pub(crate) fn region_starting_at(&self, line: usize) -> Option<FoldRegion> {
        self.regions
            .binary_search_by_key(&line, |region| region.start)
            .ok()
            .map(|index| self.regions[index])
    }

    /// Returns whether a foldable region starts on `line`.
    pub(crate) fn is_foldable(&self, line: usize) -> bool {
        self.region_starting_at(line).is_some()
    }

    /// Returns whether any foldable region exists in the document.
    pub(crate) fn has_regions(&self) -> bool {
        !self.regions.is_empty()
    }

    /// Returns whether at least one region is currently folded.
    pub(crate) fn has_folded(&self) -> bool {
        !self.folded.is_empty()
    }

    /// Returns the start line of the innermost region covering `line`, if any.
    pub(crate) fn enclosing_start(&self, line: usize) -> Option<usize> {
        let index = self.regions.partition_point(|region| region.start < line);
        self.regions
            .get(..index)?
            .iter()
            .rev()
            .find(|region| region.end >= line)
            .map(|region| region.start)
    }

    /// Returns whether the region starting on `line` is currently folded.
    pub(crate) fn is_folded(&self, line: usize) -> bool {
        self.folded.contains(&line)
    }

    /// Folds or unfolds the region starting on `line`.
    ///
    /// Returns `false` when no region starts there.
    #[cfg(test)]
    pub(crate) fn toggle(&mut self, line: usize) -> bool {
        if !self.is_foldable(line) {
            return false;
        }
        if !self.folded.remove(&line) {
            self.folded.insert(line);
        }
        self.rebuild_hidden();
        true
    }

    /// Explicitly folds or unfolds the region starting on `line`.
    pub(crate) fn set_folded(&mut self, line: usize, folded: bool) -> bool {
        if !self.is_foldable(line) {
            return false;
        }
        let changed = if folded {
            self.folded.insert(line)
        } else {
            self.folded.remove(&line)
        };
        if changed {
            self.rebuild_hidden();
        }
        changed
    }

    /// Folds every foldable region.
    pub(crate) fn fold_all(&mut self) {
        self.folded = self.regions.iter().map(|region| region.start).collect();
        self.rebuild_hidden();
    }

    /// Unfolds every folded region.
    pub(crate) fn unfold_all(&mut self) {
        self.folded.clear();
        self.rebuild_hidden();
    }

    /// Returns whether `line` is hidden inside a folded region.
    pub(crate) fn is_hidden(&self, line: usize) -> bool {
        let index = self.hidden.partition_point(|range| range.start <= line);
        index > 0
            && self
                .hidden
                .get(index.saturating_sub(1))
                .is_some_and(|range| line <= range.end)
    }

    /// Returns the folded block hiding `line`, if any.
    pub(crate) fn hidden_block(&self, line: usize) -> Option<FoldRegion> {
        let index = self.hidden.partition_point(|range| range.start <= line);
        let range = self.hidden.get(index.saturating_sub(1))?;
        (line >= range.start && line <= range.end).then_some(*range)
    }

    /// Unfolds the folded block that hides `line`; returns `true` if a block
    /// was unfolded.
    pub(crate) fn unfold_enclosing(&mut self, line: usize) -> bool {
        let Some(range) = self.hidden_block(line) else {
            return false;
        };
        let start = range.start.saturating_sub(1);
        let changed = self.folded.remove(&start);
        if changed {
            self.rebuild_hidden();
        }
        changed
    }

    /// Returns the first visible line at or after `line`, or `line_count` when
    /// the rest of the document is hidden.
    pub(crate) fn next_visible(&self, mut line: usize, line_count: usize) -> usize {
        if line_count == 0 {
            return 0;
        }
        let last = line_count - 1;
        loop {
            if line > last {
                return line_count;
            }
            let Some(range) = self.hidden_block(line) else {
                return line;
            };
            line = range.end.saturating_add(1);
        }
    }

    /// Returns the number of visible lines in a document with `line_count`
    /// lines.
    pub(crate) fn visible_count(&self, line_count: usize) -> usize {
        let mut hidden = 0usize;
        for range in &self.hidden {
            if range.start >= line_count {
                break;
            }
            let end = range.end.min(line_count.saturating_sub(1));
            if end >= range.start {
                hidden = hidden.saturating_add(end - range.start + 1);
            }
        }
        line_count.saturating_sub(hidden)
    }

    /// Returns the visible-line ordinal of document `line`.
    pub(crate) fn visible_ordinal(&self, line: usize) -> usize {
        let mut hidden_before = 0usize;
        for range in &self.hidden {
            if range.start >= line {
                break;
            }
            let end = range.end.min(line.saturating_sub(1));
            if end >= range.start {
                hidden_before = hidden_before.saturating_add(end - range.start + 1);
            }
        }
        line.saturating_sub(hidden_before)
    }

    /// Maps a visible-line ordinal back to a document line.
    pub(crate) fn line_at_ordinal(&self, ordinal: usize, line_count: usize) -> usize {
        let mut shift = 0usize;
        for range in &self.hidden {
            let start_ordinal = range.start.saturating_sub(shift);
            let length = range.end.saturating_sub(range.start).saturating_add(1);
            if ordinal < start_ordinal {
                break;
            }
            shift = shift.saturating_add(length);
        }
        ordinal
            .saturating_add(shift)
            .min(line_count.saturating_sub(1))
    }

    #[cfg(test)]
    pub(crate) fn region_count(&self) -> usize {
        self.regions.len()
    }
}

/// Computes foldable regions for `text` using `style`.
///
/// Returned regions are sorted by start line, with a single region per start
/// (the outermost when several blocks open on the same line).
pub(crate) fn compute_regions(
    text: &str,
    style: FoldStyle,
    language: Option<&Language>,
) -> Vec<FoldRegion> {
    let mut regions = match style {
        FoldStyle::None => Vec::new(),
        FoldStyle::Brace => scan_braces(text, language),
        FoldStyle::Indent => scan_indent(text),
        FoldStyle::Markup => scan_markup(text),
        FoldStyle::Markdown => scan_markdown(text),
    };
    regions.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut merged: Vec<FoldRegion> = Vec::with_capacity(regions.len());
    for region in regions {
        if region.end <= region.start {
            continue;
        }
        match merged.last_mut() {
            Some(last) if last.start == region.start => {
                last.end = last.end.max(region.end);
            }
            _ => merged.push(region),
        }
    }
    merged
}

fn bracket_matches(open: u8, close: u8) -> bool {
    matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}'))
}

/// Leading indentation width of `line`, expanding tabs to 4-column stops.
fn indent_width(line: &str) -> usize {
    let mut width = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => width = width.saturating_add(1),
            '\t' => width = width.saturating_add(4 - (width % 4)),
            _ => break,
        }
        if width > 4096 {
            break;
        }
    }
    width
}

fn scan_braces(text: &str, language: Option<&Language>) -> Vec<FoldRegion> {
    let bytes = text.as_bytes();
    let mut regions = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut line = 0usize;
    let mut index = 0usize;
    let definition = language.map(Language::definition);
    let line_comments: &[String] = definition.map_or(&[], |def| def.line_comments.as_slice());
    let block_comment = definition.and_then(|def| def.block_comment.as_ref());
    let quotes: Vec<u8> = definition
        .map(|def| {
            def.string_delimiters
                .iter()
                .filter_map(|delim| delim.as_bytes().first().copied())
                .collect()
        })
        .unwrap_or_default();

    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\n' => {
                line += 1;
                index += 1;
                continue;
            }
            b'\r' => {
                line += 1;
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
            _ => {}
        }
        if line_comments
            .iter()
            .any(|prefix| !prefix.is_empty() && bytes[index..].starts_with(prefix.as_bytes()))
        {
            while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
                index += 1;
            }
            continue;
        }
        if let Some(comment) = block_comment {
            if !comment.start.is_empty() && bytes[index..].starts_with(comment.start.as_bytes()) {
                index += comment.start.len();
                let mut depth = 1usize;
                while index < bytes.len() && depth > 0 {
                    if bytes[index] == b'\n' {
                        line += 1;
                        index += 1;
                    } else if bytes[index] == b'\r' {
                        if bytes.get(index + 1) == Some(&b'\n') {
                            index += 1;
                        } else {
                            line += 1;
                        }
                        index += 1;
                    } else if comment.nested && bytes[index..].starts_with(comment.start.as_bytes())
                    {
                        depth += 1;
                        index += comment.start.len();
                    } else if bytes[index..].starts_with(comment.end.as_bytes()) {
                        depth -= 1;
                        index += comment.end.len();
                    } else {
                        index += 1;
                    }
                }
                continue;
            }
        }
        if quotes.contains(&byte) {
            let quote = byte;
            // Single quotes are often Rust lifetimes; only treat them as a
            // string when a closing quote follows on the same line.
            if quote == b'\'' {
                let mut probe = index + 1;
                let mut closed = false;
                if probe < bytes.len() && bytes[probe] == b'\\' {
                    probe = probe.saturating_add(2);
                    if probe < bytes.len() && bytes[probe] == b'\'' {
                        closed = true;
                        probe += 1;
                    }
                } else if probe + 1 < bytes.len() && bytes[probe + 1] == b'\'' {
                    closed = true;
                    probe += 2;
                }
                if closed {
                    index = probe;
                    continue;
                }
                index += 1;
                continue;
            }
            index += 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'\\' => index = index.saturating_add(2),
                    b'\n' => {
                        line += 1;
                        index += 1;
                        break;
                    }
                    b'\r' => {
                        line += 1;
                        if bytes.get(index + 1) == Some(&b'\n') {
                            index += 2;
                        } else {
                            index += 1;
                        }
                        break;
                    }
                    current if current == quote => {
                        index += 1;
                        break;
                    }
                    _ => index += 1,
                }
            }
            continue;
        }
        match byte {
            b'{' | b'[' | b'(' => {
                stack.push((byte, line));
                index += 1;
            }
            b'}' | b']' | b')' => {
                if let Some(&(open, open_line)) = stack.last() {
                    if bracket_matches(open, byte) {
                        stack.pop();
                        if line > open_line {
                            regions.push(FoldRegion {
                                start: open_line,
                                end: line,
                            });
                        }
                    }
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    regions
}

fn scan_indent(text: &str) -> Vec<FoldRegion> {
    let mut regions = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut last_nonblank: Option<usize> = None;
    for (index, raw_line) in text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.trim().is_empty() {
            continue;
        }
        let width = indent_width(line);
        while let Some(&(parent_width, start)) = stack.last() {
            if width <= parent_width {
                stack.pop();
                if let Some(end) = last_nonblank.filter(|end| *end > start) {
                    regions.push(FoldRegion { start, end });
                }
            } else {
                break;
            }
        }
        stack.push((width, index));
        last_nonblank = Some(index);
    }
    while let Some((_, start)) = stack.pop() {
        if let Some(end) = last_nonblank.filter(|end| *end > start) {
            regions.push(FoldRegion { start, end });
        }
    }
    regions
}

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn scan_markup(text: &str) -> Vec<FoldRegion> {
    let bytes = text.as_bytes();
    let mut regions = Vec::new();
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut line = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                line += 1;
                index += 1;
                continue;
            }
            b'\r' => {
                line += 1;
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
            b'<' => {}
            _ => {
                index += 1;
                continue;
            }
        }
        if bytes[index..].starts_with(b"<!--") {
            index += 4;
            while index < bytes.len() && !bytes[index..].starts_with(b"-->") {
                if bytes[index] == b'\n'
                    || (bytes[index] == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
                {
                    line += 1;
                }
                index += 1;
            }
            index = index.saturating_add(3).min(bytes.len());
            continue;
        }
        if bytes[index..].starts_with(b"<![CDATA[") {
            index += 9;
            while index < bytes.len() && !bytes[index..].starts_with(b"]]>") {
                if bytes[index] == b'\n'
                    || (bytes[index] == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
                {
                    line += 1;
                }
                index += 1;
            }
            index = index.saturating_add(3).min(bytes.len());
            continue;
        }
        let start = index;
        let open_line = line;
        index += 1;
        if index >= bytes.len() {
            break;
        }
        let closing = bytes[index] == b'/';
        if closing {
            index += 1;
        }
        if index < bytes.len() && matches!(bytes[index], b'!' | b'?') {
            // Doctype or processing instruction: skip to the closing `>`.
            while index < bytes.len() && bytes[index] != b'>' {
                if bytes[index] == b'\n'
                    || (bytes[index] == b'\r' && bytes.get(index + 1) != Some(&b'\n'))
                {
                    line += 1;
                }
                index += 1;
            }
            index = index.saturating_add(1).min(bytes.len());
            continue;
        }
        let name_start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || matches!(bytes[index], b'-' | b'_' | b':' | b'.'))
        {
            index += 1;
        }
        let name = text
            .get(name_start..index)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.is_empty() {
            index = start + 1;
            continue;
        }
        let mut quote: Option<u8> = None;
        let mut self_closing = false;
        let mut last_significant = 0u8;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte == b'\n' || (byte == b'\r' && bytes.get(index + 1) != Some(&b'\n')) {
                line += 1;
            }
            if let Some(active) = quote {
                if byte == active {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'>' {
                self_closing = last_significant == b'/';
                index += 1;
                break;
            } else if !byte.is_ascii_whitespace() {
                last_significant = byte;
            }
            index += 1;
        }
        let end_line = line;
        if closing {
            if let Some(position) = stack.iter().rposition(|(open, _)| *open == name) {
                let (_, open_line) = stack.remove(position);
                if end_line > open_line {
                    regions.push(FoldRegion {
                        start: open_line,
                        end: end_line,
                    });
                }
            }
        } else if !self_closing && !VOID_ELEMENTS.contains(&name.as_str()) {
            stack.push((name, open_line));
        }
    }
    regions
}

/// Returns the ATX heading level of `line`, if it is a Markdown heading.
fn markdown_heading_level(line: &str) -> Option<usize> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    match trimmed.as_bytes().get(hashes) {
        None => Some(hashes),
        Some(b' ') | Some(b'\t') => Some(hashes),
        _ => None,
    }
}

fn scan_markdown(text: &str) -> Vec<FoldRegion> {
    let lines: Vec<&str> = text.split('\n').collect();
    let last_content = lines
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| !line.trim_end_matches('\r').trim().is_empty())
        .map_or(0, |(index, _)| index);
    let headings: Vec<(usize, usize)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            markdown_heading_level(line).map(|level| (index, level))
        })
        .collect();
    let mut regions = Vec::new();
    for (position, &(start, level)) in headings.iter().enumerate() {
        let next = headings[position + 1..]
            .iter()
            .find(|(_, next_level)| *next_level <= level)
            .map(|(next_start, _)| next_start.saturating_sub(1))
            .unwrap_or(last_content);
        if next > start {
            regions.push(FoldRegion { start, end: next });
        }
    }
    regions
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_syntax::LanguageRegistry;

    fn language(id: &str) -> Language {
        LanguageRegistry::with_builtins()
            .find(id)
            .expect("builtin language")
            .clone()
    }

    fn regions(text: &str, id: &str) -> Vec<FoldRegion> {
        let language = language(id);
        compute_regions(text, language.fold_style(), Some(&language))
    }

    #[test]
    fn json_folds_nested_objects_and_arrays() {
        let text = "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {\n    \"c\": 3\n  }\n}";
        let found = regions(text, "json");
        assert_eq!(
            found,
            vec![
                FoldRegion { start: 0, end: 8 },
                FoldRegion { start: 1, end: 4 },
                FoldRegion { start: 5, end: 7 },
            ]
        );
    }

    #[test]
    fn json_braces_in_strings_and_comments_are_ignored() {
        let text = "{\n  \"open\": \"{\",\n  // {\n  /* [ */\n  \"ok\": true\n}";
        let found = regions(text, "json");
        assert_eq!(found, vec![FoldRegion { start: 0, end: 5 }]);
    }

    #[test]
    fn crlf_documents_report_real_line_numbers_for_folds() {
        let text = "{\r\n  \"a\": [\r\n    {\r\n      \"x\": \"[1]\"\r\n    }, {\r\n      \"y\": 2\r\n    }\r\n  ]\r\n}";
        let found = regions(text, "json");
        assert_eq!(
            found,
            vec![
                FoldRegion { start: 0, end: 8 },
                FoldRegion { start: 1, end: 7 },
                FoldRegion { start: 2, end: 4 },
                FoldRegion { start: 4, end: 6 },
            ]
        );

        let html = "<div>\r\n  <section>\r\n    <p>hi</p>\r\n  </section>\r\n</div>\r\n";
        let markup_found = regions(html, "html");
        assert_eq!(
            markup_found,
            vec![
                FoldRegion { start: 0, end: 4 },
                FoldRegion { start: 1, end: 3 },
            ]
        );

        // Lone CR line endings work as well.
        let lone_cr = "{\r  \"a\": [\r    1\r  ]\r}";
        let cr_found = regions(lone_cr, "json");
        assert_eq!(
            cr_found,
            vec![
                FoldRegion { start: 0, end: 4 },
                FoldRegion { start: 1, end: 3 },
            ]
        );
    }

    #[test]
    fn single_line_blocks_do_not_create_regions() {
        let found = regions("{\"a\": 1}\n[1, 2]\n", "json");
        assert!(found.is_empty());
    }

    #[test]
    fn indent_languages_fold_blocks_by_indentation() {
        let text = "def greet(name):\n    if name:\n        return name\n    return none\n\nprint(greet)\n";
        let found = regions(text, "python");
        assert_eq!(
            found,
            vec![
                FoldRegion { start: 0, end: 3 },
                FoldRegion { start: 1, end: 2 },
            ]
        );
    }

    #[test]
    fn markup_folds_matching_tags_and_skips_void_elements() {
        let text = "<div>\n  <br>\n  <p>hi</p>\n  <span>\n    x\n  </span>\n</div>\n";
        let found = regions(text, "html");
        assert_eq!(
            found,
            vec![
                FoldRegion { start: 0, end: 6 },
                FoldRegion { start: 3, end: 5 },
            ]
        );
    }

    #[test]
    fn markdown_folds_sections_by_heading_level() {
        let text = "# Title\ntext\n## Sub\nmore\n# Next\nbody";
        let found = regions(text, "markdown");
        assert_eq!(
            found,
            vec![
                FoldRegion { start: 0, end: 3 },
                FoldRegion { start: 2, end: 3 },
                FoldRegion { start: 4, end: 5 },
            ]
        );
    }

    #[test]
    fn enclosing_start_picks_the_innermost_covering_region() {
        let text = "{\n  \"a\": {\n    \"b\": [\n      1\n    ]\n  }\n}";
        let regions = regions(text, "json");
        let state = FoldingState {
            regions,
            ..FoldingState::default()
        };
        assert_eq!(state.enclosing_start(3), Some(2));
        assert_eq!(state.enclosing_start(5), Some(1));
        assert_eq!(state.enclosing_start(6), Some(0));
        assert_eq!(state.enclosing_start(0), None);
        assert_eq!(state.enclosing_start(7), None);
    }

    #[test]
    fn folding_state_hides_lines_and_maps_visible_ordinals() {
        let language = language("json");
        let document = Document::from_text("{\n\"a\": [\n1,\n2\n],\n\"b\": 2\n}");
        let mut state = FoldingState::default();
        state.sync(&document, Some(&language), 1, None, FOLD_LIMIT_BYTES);
        assert_eq!(state.region_count(), 2);
        assert!(state.toggle(1));
        assert!(state.is_folded(1));
        for line in 2..=4 {
            assert!(state.is_hidden(line), "line {line}");
        }
        assert!(!state.is_hidden(0));
        assert!(!state.is_hidden(5));
        assert_eq!(state.visible_count(document.line_count()), 4);
        assert_eq!(state.next_visible(2, document.line_count()), 5);
        assert_eq!(state.visible_ordinal(0), 0);
        assert_eq!(state.visible_ordinal(5), 2);
        assert_eq!(state.line_at_ordinal(2, document.line_count()), 5);
        assert!(state.unfold_enclosing(3));
        assert!(!state.is_hidden(2));
        assert!(!state.is_folded(1));

        state.fold_all();
        assert!(state.is_hidden(6));
        state.unfold_all();
        assert!(!state.is_hidden(6));

        // A block folded through the last line leaves no visible line after it.
        let document = Document::from_text("[\n1\n]");
        let mut state = FoldingState::default();
        state.sync(&document, Some(&language), 2, None, FOLD_LIMIT_BYTES);
        assert!(state.toggle(0));
        assert_eq!(
            state.next_visible(1, document.line_count()),
            document.line_count()
        );
        assert_eq!(state.visible_count(document.line_count()), 1);
        assert_eq!(state.visible_ordinal(0), 0);
        assert_eq!(state.line_at_ordinal(0, document.line_count()), 0);
    }
}
