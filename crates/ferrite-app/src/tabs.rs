//! Document tabs and the incremental syntax-highlighting cache.
//!
//! Highlighting is line oriented: only the lines around the viewport are
//! tokenized. [`LexerState`] checkpoints every [`CHECKPOINT_INTERVAL`] lines
//! let the cache resume near any scroll position without re-lexing the whole
//! file, and edits only drop entries from the changed line downwards.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use ferrite_config::RemoteLocation;
use ferrite_core::{find_all, Document, Editor, SearchOptions};
use ferrite_syntax::{lex_line, Language, LexerState};

use crate::binary_view::BinaryView;
use crate::column::ColumnSelection;
use crate::folding::{FoldRegion, FoldingState};
use crate::text::{build_display_line, DisplayLine};

/// Distance between stored lexer-state checkpoints, in lines.
pub(crate) const CHECKPOINT_INTERVAL: usize = 128;
/// Extra lines tokenized before and after the viewport.
const CACHE_MARGIN: usize = 256;
/// Upper bound on cached lines before entries far from the viewport are evicted.
const MAX_CACHED_LINES: usize = 16_384;

/// Line cache feeding the virtualized editor view.
#[derive(Debug, Default)]
pub(crate) struct HighlightCache {
    lines: HashMap<usize, DisplayLine>,
    checkpoints: BTreeMap<usize, LexerState>,
    tab_width: usize,
    spans_enabled: bool,
    whitespace: bool,
    /// Whether Markdown lines are projected as rich text.
    rich_enabled: bool,
    /// Caret line whose markup markers stay visible in rich mode.
    rich_caret: Option<usize>,
}

impl HighlightCache {
    /// Drops every cached line and checkpoint.
    pub(crate) fn reset(&mut self) {
        self.lines.clear();
        self.checkpoints.clear();
    }

    /// Drops cached state that may have been affected by an edit starting on
    /// `line`.
    ///
    /// Lines before `line` are untouched by the edit. Checkpoints store the
    /// state *before* a line, so only checkpoints after `line` are stale.
    pub(crate) fn invalidate_from(&mut self, line: usize) {
        self.lines.retain(|&idx, _| idx < line);
        drop(self.checkpoints.split_off(&line.saturating_add(1)));
    }

    /// Ensures the lines `first..=last` are cached for rendering.
    ///
    /// `language` is `None` when highlighting is disabled or skipped for large
    /// files; display text is still cached in that case.
    #[cfg(test)]
    pub(crate) fn prepare(
        &mut self,
        doc: &Document,
        language: Option<&Language>,
        tab_width: usize,
        show_whitespace: bool,
        first: usize,
        last: usize,
    ) {
        self.configure(tab_width, language.is_some(), show_whitespace, None);
        let line_count = doc.line_count();
        if line_count == 0 {
            return;
        }
        let end = last.min(line_count - 1);
        if first > end {
            return;
        }
        self.ensure_run(doc, language, first, end, line_count);
        self.evict(first, end);
    }

    /// Ensures only the given (possibly non-contiguous) document lines are
    /// cached, for the folding-aware view where hidden blocks skip ahead.
    pub(crate) fn prepare_lines(
        &mut self,
        doc: &Document,
        language: Option<&Language>,
        tab_width: usize,
        show_whitespace: bool,
        lines: &[usize],
        rich_caret: Option<usize>,
    ) {
        self.configure(tab_width, language.is_some(), show_whitespace, rich_caret);
        let line_count = doc.line_count();
        if line_count == 0 || lines.is_empty() {
            return;
        }
        let last_line = line_count - 1;
        let mut run_first = lines[0].min(last_line);
        let mut run_last = run_first;
        let first = run_first;
        let mut last = run_first;
        for &line in lines.iter().skip(1) {
            let line = line.min(last_line);
            if line == run_last.saturating_add(1) {
                run_last = line;
            } else {
                self.ensure_run(doc, language, run_first, run_last, line_count);
                run_first = line;
                run_last = line;
            }
            last = line;
        }
        self.ensure_run(doc, language, run_first, run_last, line_count);
        self.evict(first, last);
    }

    fn configure(
        &mut self,
        tab_width: usize,
        spans: bool,
        show_whitespace: bool,
        rich_caret: Option<usize>,
    ) {
        let tab_width = tab_width.max(1);
        let rich_enabled = rich_caret.is_some();
        if self.tab_width != tab_width
            || self.spans_enabled != spans
            || self.whitespace != show_whitespace
            || self.rich_enabled != rich_enabled
        {
            self.reset();
            self.tab_width = tab_width;
            self.spans_enabled = spans;
            self.whitespace = show_whitespace;
            self.rich_enabled = rich_enabled;
            self.rich_caret = rich_caret;
            return;
        }
        if self.rich_caret != rich_caret {
            // Only the two affected lines change between raw and rendered
            // form; everything else stays cached.
            if let Some(old) = self.rich_caret {
                self.lines.remove(&old);
            }
            if let Some(new) = rich_caret {
                self.lines.remove(&new);
            }
            self.rich_caret = rich_caret;
        }
    }

    fn ensure_run(
        &mut self,
        doc: &Document,
        language: Option<&Language>,
        first: usize,
        last: usize,
        line_count: usize,
    ) {
        if first > last || line_count == 0 {
            return;
        }
        let end = last.min(line_count - 1);
        match language {
            Some(language) => {
                let cached = (first..=end).all(|idx| self.lines.contains_key(&idx));
                if !cached {
                    self.lex_range(doc, language, first, end, line_count);
                }
            }
            None => {
                let tab_width = self.tab_width;
                let show_whitespace = self.whitespace;
                for idx in first..=end {
                    match self.lines.entry(idx) {
                        Entry::Occupied(_) => {}
                        Entry::Vacant(slot) => {
                            if let Ok(text) = doc.read_line_text(idx) {
                                slot.insert(build_display_line(
                                    &text,
                                    &[],
                                    tab_width,
                                    show_whitespace,
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Returns the cached projection of `line`, if present.
    pub(crate) fn line(&self, line: usize) -> Option<&DisplayLine> {
        self.lines.get(&line)
    }

    fn lex_range(
        &mut self,
        doc: &Document,
        language: &Language,
        first: usize,
        last: usize,
        line_count: usize,
    ) {
        let tab_width = self.tab_width;
        let show_whitespace = self.whitespace;
        let rich_caret = self.rich_caret;
        let want_from = first.saturating_sub(CACHE_MARGIN);
        let want_to = last.saturating_add(CACHE_MARGIN).min(line_count - 1);
        let (start, mut state) = match self.checkpoints.range(..=want_from).next_back() {
            Some((&idx, &state)) => (idx, state),
            None => (0, LexerState::new()),
        };
        for idx in start..=want_to {
            if idx % CHECKPOINT_INTERVAL == 0 {
                self.checkpoints.insert(idx, state);
            }
            let Ok(text) = doc.read_line_text(idx) else {
                break;
            };
            let in_fence = state.in_markdown_fence();
            let spans = lex_line(language, &text, &mut state);
            if idx >= want_from && !self.lines.contains_key(&idx) {
                let line = match rich_caret {
                    Some(caret) => {
                        let code_block = in_fence || crate::markdown::is_fence_delimiter(&text);
                        crate::markdown::build_rich_line(&text, code_block, idx == caret, tab_width)
                    }
                    None => build_display_line(&text, &spans, tab_width, show_whitespace),
                };
                self.lines.insert(idx, line);
            }
        }
    }

    fn evict(&mut self, first: usize, last: usize) {
        if self.lines.len() <= MAX_CACHED_LINES {
            return;
        }
        let keep_from = first.saturating_sub(CACHE_MARGIN * 2);
        let keep_to = last.saturating_add(CACHE_MARGIN * 2);
        self.lines
            .retain(|&idx, _| idx >= keep_from && idx <= keep_to);
    }

    #[cfg(test)]
    fn cached_lines(&self) -> usize {
        self.lines.len()
    }

    #[cfg(test)]
    fn checkpoint_count(&self) -> usize {
        self.checkpoints.len()
    }
}

/// Lightweight on-disk identity used to notice external edits to open files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileStamp {
    /// File length in bytes.
    pub(crate) len: u64,
    /// Last modification time, when the filesystem reports one.
    pub(crate) modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    /// Captures the current stamp of `path`, or `None` when it is missing or
    /// not a regular file.
    pub(crate) fn read(path: &std::path::Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// One open document shown in the tab bar.
#[derive(Debug)]
pub(crate) struct Tab {
    /// Stable identity used by close-request queues.
    pub(crate) id: u64,
    /// Name shown in the tab bar and window title.
    pub(crate) display_name: String,
    /// Editing state, undo history and document.
    pub(crate) editor: Editor,
    /// Read-only hexadecimal/binary view when this tab shows a non-text file.
    pub(crate) binary: Option<BinaryView>,
    /// SSH origin when this tab is a cached remote file rather than a plain
    /// local file; saves upload the buffer back to this location.
    pub(crate) remote: Option<RemoteLocation>,
    /// Language used for highlighting.
    pub(crate) language_id: String,
    /// Top visible line.
    pub(crate) scroll_line: usize,
    /// Fraction of a line scrolled above the top line, in `[0, 1)`.
    pub(crate) scroll_frac: f32,
    /// Horizontal scroll in logical points.
    pub(crate) scroll_x: f32,
    /// Widest line drawn during the last frame, in logical points.
    pub(crate) content_width: f32,
    /// Scroll the view to the caret on the next frame.
    pub(crate) reveal_caret: bool,
    /// Number of text rows visible during the last frame.
    pub(crate) visible_rows: usize,
    /// Highlight cache.
    pub(crate) highlight: HighlightCache,
    /// Code-folding regions and folded state.
    pub(crate) folding: FoldingState,
    /// Editor revision the cache has been synchronized with.
    pub(crate) seen_revision: u64,
    /// Bookmarked line numbers, kept sorted.
    pub(crate) bookmarks: BTreeSet<usize>,
    /// Active rectangular (column) selection, if any.
    pub(crate) column: Option<ColumnSelection>,
    /// Ranges marked by "mark all matches", valid for [`Tab::marks_revision`].
    pub(crate) marks: Vec<std::ops::Range<usize>>,
    /// Editor revision the mark ranges belong to.
    pub(crate) marks_revision: u64,
    /// Line count seen during the previous synchronisation, used to shift
    /// bookmarks across insertions and deletions.
    seen_line_count: usize,
    /// Last observed on-disk stamp for a local file; `None` for untitled and
    /// remote-cache tabs.
    pub(crate) disk_stamp: Option<FileStamp>,
    /// Whether the backing local file has been observed missing on disk.
    pub(crate) disk_missing: bool,
    /// Clipboard text emitted by the editor view, drained by the app into
    /// the clipboard history.
    pub(crate) pending_clipboard: Option<String>,
    /// Cached key (selected word, editor revision) for the smart highlight.
    smart_highlight_key: Option<(String, u64)>,
    /// Ranges of the selected word's other occurrences in this document.
    pub(crate) smart_highlight_ranges: Vec<Range<usize>>,
}

impl Tab {
    /// Creates a tab over `editor` using `language_id`.
    pub(crate) fn new(
        id: u64,
        editor: Editor,
        display_name: impl Into<String>,
        language_id: impl Into<String>,
    ) -> Self {
        let seen_revision = editor.revision();
        let seen_line_count = editor.document().line_count();
        Self {
            id,
            display_name: display_name.into(),
            editor,
            binary: None,
            remote: None,
            language_id: language_id.into(),
            scroll_line: 0,
            scroll_frac: 0.0,
            scroll_x: 0.0,
            content_width: 0.0,
            reveal_caret: false,
            visible_rows: 24,
            highlight: HighlightCache::default(),
            folding: FoldingState::default(),
            seen_revision,
            bookmarks: BTreeSet::new(),
            column: None,
            marks: Vec::new(),
            marks_revision: seen_revision,
            seen_line_count,
            disk_stamp: None,
            disk_missing: false,
            pending_clipboard: None,
            smart_highlight_key: None,
            smart_highlight_ranges: Vec::new(),
        }
    }

    /// Returns the backing file path, whether the tab is in text or
    /// hexadecimal/binary view.
    pub(crate) fn file_path(&self) -> Option<&std::path::Path> {
        match &self.binary {
            Some(binary) => Some(binary.path.as_path()),
            None => self.editor.document().path(),
        }
    }

    /// Enters hexadecimal/binary view, discarding the now-hidden text editor
    /// state only for clean documents (the caller checks dirty state first).
    pub(crate) fn set_binary_view(&mut self, view: BinaryView) {
        self.binary = Some(view);
        self.editor = Editor::new();
        self.reset_highlight();
        self.folding = FoldingState::default();
        self.bookmarks.clear();
        self.clear_marks();
        self.column = None;
        self.scroll_line = 0;
        self.scroll_frac = 0.0;
        self.scroll_x = 0.0;
        self.reveal_caret = false;
        self.content_width = 0.0;
        self.seen_revision = self.editor.revision();
        self.seen_line_count = self.editor.document().line_count();
        self.smart_highlight_key = None;
        self.smart_highlight_ranges.clear();
        self.pending_clipboard = None;
    }

    /// Leaves hexadecimal/binary view and installs a freshly opened editor.
    pub(crate) fn clear_binary_view(&mut self, editor: Editor) {
        self.binary = None;
        self.editor = editor;
        self.reset_highlight();
        self.folding = FoldingState::default();
        self.bookmarks.clear();
        self.clear_marks();
        self.column = None;
        self.scroll_line = 0;
        self.scroll_frac = 0.0;
        self.scroll_x = 0.0;
        self.reveal_caret = false;
        self.content_width = 0.0;
        self.seen_revision = self.editor.revision();
        self.seen_line_count = self.editor.document().line_count();
        self.smart_highlight_key = None;
        self.smart_highlight_ranges.clear();
        self.pending_clipboard = None;
    }

    /// Recomputes the "smart highlighter" ranges for the currently selected
    /// single-line text (used by double-click word highlighting). Matching is
    /// case-sensitive and, for identifier-like selections, whole-word.
    pub(crate) fn sync_smart_highlight(&mut self) {
        let selection = self.editor.selection();
        if self.editor.has_multiple_selections() || selection.is_empty() {
            if self.smart_highlight_key.take().is_some() {
                self.smart_highlight_ranges.clear();
            }
            return;
        }
        let Some(text) = self.editor.selected_text() else {
            if self.smart_highlight_key.take().is_some() {
                self.smart_highlight_ranges.clear();
            }
            return;
        };
        if text.is_empty() || text.len() > 160 || text.contains('\n') || text.trim().is_empty() {
            if self.smart_highlight_key.take().is_some() {
                self.smart_highlight_ranges.clear();
            }
            return;
        }
        let key = (text.clone(), self.editor.revision());
        if self.smart_highlight_key.as_ref() == Some(&key) {
            return;
        }
        let is_word = text.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
        let options = SearchOptions {
            case_sensitive: true,
            whole_word: is_word,
            ..SearchOptions::default()
        };
        let ranges = match find_all(self.editor.document(), &text, &options) {
            Ok(matches) => matches.into_iter().map(|m| m.range()).collect(),
            Err(_) => Vec::new(),
        };
        self.smart_highlight_key = Some(key);
        self.smart_highlight_ranges = ranges;
    }

    /// Returns the mark ranges when they still match the current revision.
    ///
    /// Editing the document invalidates marks because their offsets shift.
    pub(crate) fn marks(&self) -> &[std::ops::Range<usize>] {
        if self.marks_revision == self.editor.revision() {
            &self.marks
        } else {
            &[]
        }
    }

    /// Replaces the marked ranges with `ranges` for the current revision.
    pub(crate) fn set_marks(&mut self, ranges: Vec<std::ops::Range<usize>>) {
        self.marks_revision = self.editor.revision();
        self.marks = ranges;
    }

    /// Removes all marked ranges.
    pub(crate) fn clear_marks(&mut self) {
        self.marks.clear();
        self.marks_revision = self.editor.revision();
    }

    /// Whether the tab has unsaved changes (text editor or binary overlay).
    pub(crate) fn is_dirty(&self) -> bool {
        self.binary
            .as_ref()
            .map_or_else(|| self.editor.is_dirty(), |binary| binary.is_dirty())
    }

    /// Tab label with a dirty marker.
    pub(crate) fn title(&self) -> String {
        if self.is_dirty() {
            format!("{} *", self.display_name)
        } else {
            self.display_name.clone()
        }
    }

    /// Brings the highlight cache in sync with edits applied since the last
    /// frame.
    pub(crate) fn sync_highlight(&mut self) {
        let revision = self.editor.revision();
        if revision == self.seen_revision {
            return;
        }
        let offset = self.editor.last_edit_offset();
        let line = self.editor.document().line_of_offset(offset);
        self.highlight.invalidate_from(line);
        self.sync_bookmarks(line);
        self.seen_revision = revision;
    }

    /// Shifts bookmarks after an edit around `edit_line`.
    fn sync_bookmarks(&mut self, edit_line: usize) {
        let new_count = self.editor.document().line_count();
        if new_count == self.seen_line_count {
            return;
        }
        let last_line = new_count.saturating_sub(1);
        let old = std::mem::take(&mut self.bookmarks);
        if new_count > self.seen_line_count {
            let added = new_count - self.seen_line_count;
            for bookmark in old {
                let shifted = if bookmark > edit_line {
                    bookmark.saturating_add(added)
                } else {
                    bookmark
                };
                self.bookmarks.insert(shifted.min(last_line));
            }
        } else {
            let removed = self.seen_line_count - new_count;
            for bookmark in old {
                let shifted = if bookmark > edit_line {
                    bookmark.saturating_sub(removed).max(edit_line)
                } else {
                    bookmark
                };
                self.bookmarks.insert(shifted.min(last_line));
            }
        }
        self.seen_line_count = new_count;
    }

    /// Toggles a bookmark on zero-based `line`; returns `true` when added.
    pub(crate) fn toggle_bookmark(&mut self, line: usize) -> bool {
        if self.bookmarks.remove(&line) {
            false
        } else {
            self.bookmarks.insert(line);
            true
        }
    }

    /// Returns whether zero-based `line` is bookmarked.
    pub(crate) fn is_bookmarked(&self, line: usize) -> bool {
        self.bookmarks.contains(&line)
    }

    /// Returns the next bookmarked line strictly after `line`, wrapping when
    /// `wrap` is set.
    pub(crate) fn next_bookmark(&self, line: usize, wrap: bool) -> Option<usize> {
        if let Some(next) = self.bookmarks.range(line.saturating_add(1)..).next() {
            return Some(*next);
        }
        if wrap {
            self.bookmarks.iter().next().copied()
        } else {
            None
        }
    }

    /// Returns the previous bookmarked line strictly before `line`, wrapping
    /// when `wrap` is set.
    pub(crate) fn previous_bookmark(&self, line: usize, wrap: bool) -> Option<usize> {
        if let Some(previous) = self.bookmarks.range(..line).next_back() {
            return Some(*previous);
        }
        if wrap {
            self.bookmarks.iter().next_back().copied()
        } else {
            None
        }
    }

    /// Drops every bookmark in the tab.
    pub(crate) fn clear_bookmarks(&mut self) {
        self.bookmarks.clear();
    }

    /// Drops all cached highlight state, for example after a language or tab
    /// width change.
    pub(crate) fn reset_highlight(&mut self) {
        self.highlight.reset();
        self.seen_revision = self.editor.revision();
    }

    /// Brings folding regions in sync with the current document revision and
    /// language.
    pub(crate) fn sync_folding(&mut self, language: Option<&Language>, max_bytes: u64) {
        let edit_line = self
            .editor
            .document()
            .line_of_offset(self.editor.last_edit_offset());
        self.folding.sync(
            self.editor.document(),
            language,
            self.editor.revision(),
            Some(edit_line),
            max_bytes,
        );
    }

    /// Returns the foldable region starting on `line`, if any.
    pub(crate) fn fold_region(&self, line: usize) -> Option<FoldRegion> {
        self.folding.region_starting_at(line)
    }

    /// Toggles the fold starting on `line`; returns `false` when the line is
    /// not foldable.
    ///
    /// Folding a region that contains the caret moves the caret to the end of
    /// the region's visible header line so it never disappears into hidden
    /// text.
    ///
    /// # Errors
    ///
    /// Propagates caret movement errors.
    pub(crate) fn toggle_fold(&mut self, line: usize) -> ferrite_core::Result<bool> {
        let Some(region) = self.folding.region_starting_at(line) else {
            return Ok(false);
        };
        let will_fold = !self.folding.is_folded(line);
        self.folding.set_folded(line, will_fold);
        if will_fold {
            self.move_caret_out_of_fold(region)?;
        }
        Ok(true)
    }

    /// Toggles the foldable region at the caret line, or the innermost region
    /// containing the caret.
    ///
    /// Returns `Some(true)` when the region was folded, `Some(false)` when it
    /// was unfolded and `None` when the caret is not inside any foldable block.
    ///
    /// # Errors
    ///
    /// Propagates caret movement errors.
    pub(crate) fn toggle_fold_at_caret(&mut self) -> ferrite_core::Result<Option<bool>> {
        let line = self.editor.caret_line_col().0;
        let target = if self.folding.is_foldable(line) {
            Some(line)
        } else {
            self.folding.enclosing_start(line)
        };
        let Some(start) = target else {
            return Ok(None);
        };
        let Some(region) = self.folding.region_starting_at(start) else {
            return Ok(None);
        };
        let will_fold = !self.folding.is_folded(start);
        self.folding.set_folded(start, will_fold);
        if will_fold {
            self.move_caret_out_of_fold(region)?;
        }
        Ok(Some(will_fold))
    }

    /// Returns whether the document has any foldable regions.
    pub(crate) fn has_foldable_regions(&self) -> bool {
        self.folding.has_regions()
    }

    /// Returns whether at least one region is currently folded.
    pub(crate) fn has_folded_regions(&self) -> bool {
        self.folding.has_folded()
    }

    /// Folds every foldable region, moving the caret out of hidden text.
    ///
    /// # Errors
    ///
    /// Propagates caret movement errors.
    pub(crate) fn fold_all(&mut self) -> ferrite_core::Result<()> {
        self.folding.fold_all();
        let caret_line = self.editor.caret_line_col().0;
        if let Some(block) = self.folding.hidden_block(caret_line) {
            let region = FoldRegion {
                start: block.start.saturating_sub(1),
                end: block.end,
            };
            self.move_caret_out_of_fold(region)?;
        }
        Ok(())
    }

    /// Unfolds every folded region.
    pub(crate) fn unfold_all(&mut self) {
        self.folding.unfold_all();
    }

    fn move_caret_out_of_fold(&mut self, region: FoldRegion) -> ferrite_core::Result<()> {
        let (caret_line, _) = self.editor.caret_line_col();
        if caret_line > region.start && caret_line <= region.end {
            if let Ok(range) = self.editor.document().line_content_range(region.start) {
                let target = range.end.min(self.editor.document().len());
                self.editor.set_caret(target)?;
                self.reveal_caret = true;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_syntax::{LanguageRegistry, TokenKind};

    fn rust_language() -> Language {
        let registry = LanguageRegistry::with_builtins();
        registry.find("rust").expect("rust builtin").clone()
    }

    #[test]
    fn lexes_visible_lines_and_maps_tokens() {
        let language = rust_language();
        let doc = Document::from_text("fn main() {\n    let x = 1;\n}\n");
        let mut cache = HighlightCache::default();
        cache.prepare(&doc, Some(&language), 4, false, 0, 2);
        let line = cache.line(1).expect("line 1 cached");
        assert_eq!(line.display, "    let x = 1;");
        assert!(line
            .spans
            .iter()
            .any(|span| span.kind == TokenKind::Keyword));
        assert!(line.spans.iter().any(|span| span.kind == TokenKind::Number));
        // Lines inside the cache margin are tokenized ahead for smooth scrolling.
        assert!(cache.line(3).is_some());
    }

    #[test]
    fn state_carries_across_lines_for_triple_quoted_strings() {
        let registry = LanguageRegistry::with_builtins();
        let python = registry.find("python").expect("python builtin");
        let doc = Document::from_text("\"\"\"\nvalue = 1\n\"\"\"\nprint(value)\n");
        let mut cache = HighlightCache::default();
        cache.prepare(&doc, Some(python), 4, false, 0, 3);
        let inside = cache.line(1).expect("line 1");
        assert!(
            inside
                .spans
                .iter()
                .all(|span| span.kind == TokenKind::String),
            "line inside triple quotes should be a string: {:?}",
            inside.spans
        );
        let after = cache.line(3).expect("line 3");
        assert!(after
            .spans
            .iter()
            .any(|span| span.kind == TokenKind::Builtin || span.kind == TokenKind::Function));
    }

    #[test]
    fn invalidation_drops_changed_lines_and_later_checkpoints() {
        let language = rust_language();
        let doc = Document::from_text("a\nb\nc\n");
        let mut cache = HighlightCache::default();
        cache.prepare(&doc, Some(&language), 4, false, 0, 2);
        // "a\nb\nc\n" has four lines: the trailing newline opens an empty
        // fourth line.
        assert_eq!(cache.cached_lines(), 4);

        cache.invalidate_from(1);
        assert_eq!(cache.cached_lines(), 1);
        assert!(cache.line(0).is_some());
        assert!(cache.line(1).is_none());

        // Line 0 keeps its checkpoint; the initial checkpoint is always at 0.
        assert!(cache.checkpoint_count() >= 1);
        cache.prepare(&doc, Some(&language), 4, false, 0, 2);
        assert_eq!(cache.cached_lines(), 4);
    }

    #[test]
    fn edits_after_invalidation_are_relexed_with_fresh_state() {
        let registry = LanguageRegistry::with_builtins();
        let python = registry.find("python").expect("python builtin");
        let mut editor = Editor::from_text("x = 1\ny = 2\nz = 3\n");
        let mut cache = HighlightCache::default();
        cache.prepare(editor.document(), Some(python), 4, false, 0, 2);
        assert!(cache.line(1).expect("line 1").text == "y = 2");

        // Open a triple-quoted string on line 0 so line 1 becomes a string.
        editor.set_caret(0).expect("caret");
        editor.insert_text("\"\"\"\n").expect("edit");
        cache.invalidate_from(0);
        cache.prepare(editor.document(), Some(python), 4, false, 0, 3);
        let line = cache.line(1).expect("line 1 after edit");
        assert_eq!(line.text, "x = 1");
        assert!(line.spans.iter().all(|span| span.kind == TokenKind::String));
    }

    #[test]
    fn disable_highlight_produces_display_text_without_spans() {
        let doc = Document::from_text("fn main() {}\n");
        let mut cache = HighlightCache::default();
        cache.prepare(&doc, None, 4, false, 0, 0);
        let line = cache.line(0).expect("line 0");
        assert!(line.spans.is_empty());
        assert_eq!(line.display, "fn main() {}");
    }

    #[test]
    fn changing_tab_width_rebuilds_cached_lines() {
        let registry = LanguageRegistry::with_builtins();
        let plain = registry.find("plain").expect("plain builtin");
        let doc = Document::from_text("\tx\n");
        let mut cache = HighlightCache::default();
        cache.prepare(&doc, Some(plain), 4, false, 0, 0);
        assert_eq!(cache.line(0).expect("line").display, "    x");
        cache.prepare(&doc, Some(plain), 8, false, 0, 0);
        assert_eq!(cache.line(0).expect("line").display, "        x");
    }

    #[test]
    fn checkpoints_allow_jumping_into_the_middle_of_a_large_document() {
        let language = rust_language();
        let mut text = String::new();
        for idx in 0..(CHECKPOINT_INTERVAL * 4) {
            text.push_str(&format!("let value_{idx} = {idx};\n"));
        }
        let doc = Document::from_text(&text);
        let mut cache = HighlightCache::default();
        let target = CHECKPOINT_INTERVAL * 3 + 5;
        cache.prepare(&doc, Some(&language), 4, false, target, target);
        let line = cache.line(target).expect("target line cached");
        assert_eq!(line.text, format!("let value_{target} = {target};"));
        assert!(line
            .spans
            .iter()
            .any(|span| span.kind == TokenKind::Keyword));
        // Checkpoint at 0 and at every interval up to target.
        assert!(cache.checkpoint_count() >= 4);
    }

    #[test]
    fn rich_markdown_cache_only_reprojects_caret_line() {
        let registry = LanguageRegistry::with_builtins();
        let markdown = registry.find("markdown").expect("markdown builtin");
        let doc = Document::from_text("# Title\n\n**bold** text\n\n- item\n");
        let mut cache = HighlightCache::default();
        cache.prepare_lines(&doc, Some(markdown), 4, false, &[0, 1, 2, 3, 4], Some(0));
        // Caret line keeps its markers; other lines are rendered rich.
        assert_eq!(cache.line(0).expect("line 0").display, "# Title");
        assert_eq!(cache.line(2).expect("line 2").display, "bold text");
        assert_eq!(cache.line(4).expect("line 4").display, "• item");
        let long_line = cache.line(2).expect("line 2").clone();

        // Moving the caret to line 2 only rebuilds the old and new caret
        // lines; the untouched cached projection survives.
        cache.prepare_lines(&doc, Some(markdown), 4, false, &[0, 1, 2, 3, 4], Some(2));
        assert_eq!(cache.line(0).expect("line 0").display, "Title");
        assert_eq!(cache.line(2).expect("line 2").display, "**bold** text");
        assert_eq!(cache.line(4).expect("line 4").display, "• item");
        assert_ne!(cache.line(2).expect("line 2").display, long_line.display);
    }

    #[test]
    fn prepare_lines_handles_non_contiguous_visible_lines() {
        let language = rust_language();
        let mut text = String::new();
        for idx in 0..(CHECKPOINT_INTERVAL * 3) {
            text.push_str(&format!("let value_{idx} = {idx};\n"));
        }
        let doc = Document::from_text(&text);
        let mut cache = HighlightCache::default();
        let folded_target = CHECKPOINT_INTERVAL * 2 + 3;
        cache.prepare_lines(
            &doc,
            Some(&language),
            4,
            false,
            &[0, 1, folded_target],
            None,
        );
        assert!(cache.line(0).is_some());
        assert!(cache.line(1).is_some());
        let target = cache.line(folded_target).expect("target cached");
        assert!(target
            .spans
            .iter()
            .any(|span| span.kind == TokenKind::Keyword));
    }

    #[test]
    fn tab_folding_toggles_and_moves_caret_out_of_hidden_text() {
        let registry = LanguageRegistry::with_builtins();
        let json = registry.find("json").expect("json builtin");
        let mut tab = Tab::new(
            1,
            Editor::from_text("{\n  \"a\": [\n    1,\n    2\n  ]\n}"),
            "data.json",
            "json",
        );
        tab.sync_folding(Some(json), u64::MAX);
        assert_eq!(tab.fold_region(0).map(|r| r.end), Some(5));
        tab.editor.set_caret(12).expect("caret inside");
        assert!(tab.toggle_fold(0).expect("toggle"));
        assert!(tab.folding.is_folded(0));
        assert_eq!(tab.editor.caret_line_col().0, 0);
        assert!(!tab.toggle_fold(3).expect("not foldable"));
        tab.unfold_all();
        assert!(!tab.folding.is_folded(0));
        tab.fold_all().expect("fold all");
        assert!(tab.folding.is_folded(0));
        assert!(tab.folding.is_folded(0));
    }

    #[test]
    fn toggle_fold_at_caret_folds_enclosing_block_then_unfolds_it() {
        let registry = LanguageRegistry::with_builtins();
        let json = registry.find("json").expect("json builtin");
        let mut tab = Tab::new(
            1,
            Editor::from_text("{\n  \"a\": [\n    1,\n    2\n  ]\n}"),
            "data.json",
            "json",
        );
        tab.sync_folding(Some(json), u64::MAX);
        assert!(tab.has_foldable_regions());
        assert!(!tab.has_folded_regions());
        // Line 2 (the "1" element) is inside the array region starting on line 1.
        tab.editor.set_caret(14).expect("caret inside array");
        assert_eq!(tab.toggle_fold_at_caret().expect("toggle"), Some(true));
        assert!(tab.folding.is_folded(1));
        assert!(tab.folding.is_hidden(2));
        assert_eq!(tab.editor.caret_line_col().0, 1);
        // Toggling again from the header line unfolds the same region.
        assert_eq!(tab.toggle_fold_at_caret().expect("toggle"), Some(false));
        assert!(!tab.folding.is_folded(1));
        assert!(!tab.folding.is_hidden(2));

        // A line with no enclosing block reports that nothing was toggled.
        let mut plain = Tab::new(
            2,
            Editor::from_text("{\n  \"a\": 1\n}\nlet outside = 1;"),
            "data.json",
            "json",
        );
        plain.sync_folding(Some(json), u64::MAX);
        plain
            .editor
            .set_caret(plain.editor.document().len())
            .expect("caret");
        assert_eq!(plain.toggle_fold_at_caret().expect("toggle"), None);
    }

    #[test]
    fn smart_highlight_matches_whole_word_case_sensitively() {
        let mut editor = Editor::from_text("foo foobar foo Foo\nfoo");
        editor.select_range(0..3).expect("select first foo");
        let mut tab = Tab::new(1, editor, "t.txt", "plain");
        tab.sync_smart_highlight();
        assert_eq!(tab.smart_highlight_ranges, vec![0..3, 11..14, 19..22]);
        // Clearing the selection clears the highlight cache.
        tab.editor.set_caret(3).expect("collapse selection");
        tab.sync_smart_highlight();
        assert!(tab.smart_highlight_ranges.is_empty());
        // Multi-cursor selections also disable smart highlighting.
        tab.editor.select_range(0..3).expect("reselect");
        tab.editor
            .select_ranges(&[0..3, 19..22], 10)
            .expect("multi ranges");
        tab.sync_smart_highlight();
        assert!(tab.smart_highlight_ranges.is_empty());
    }
}
