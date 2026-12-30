//! Streaming document statistics.

use crate::document::Document;

/// Counts describing a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DocumentStats {
    /// Size of the document in bytes.
    pub bytes: usize,
    /// Number of logical lines.
    pub lines: usize,
    /// Number of Unicode scalar values.
    pub chars: usize,
    /// Number of whitespace-separated words.
    pub words: usize,
}

impl Document {
    /// Computes character, word and line statistics in a single streaming pass.
    ///
    /// The buffer is never materialised as one string, so the memory cost is
    /// bounded even for very large documents.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::Document;
    ///
    /// let stats = Document::from_text("hello world\nsecond line\n").stats();
    /// assert_eq!(stats.bytes, 24);
    /// assert_eq!(stats.lines, 3);
    /// assert_eq!(stats.words, 4);
    /// ```
    #[must_use]
    pub fn stats(&self) -> DocumentStats {
        let mut chars = 0usize;
        let mut words = 0usize;
        let mut in_word = false;
        if let Err(err) = self.buffer.for_each_chunk(0..self.len(), |chunk| {
            let text = std::str::from_utf8(chunk).unwrap_or("");
            for ch in text.chars() {
                chars = chars.saturating_add(1);
                if ch.is_whitespace() {
                    in_word = false;
                } else if !in_word {
                    in_word = true;
                    words = words.saturating_add(1);
                }
            }
        }) {
            log::warn!("stats scan stopped early: {err}");
        }
        DocumentStats {
            bytes: self.len(),
            lines: self.line_count(),
            chars,
            words,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;

    #[test]
    fn counts_words_chars_and_lines_across_chunks() {
        let mut editor = crate::Editor::from_text("alpha beta\ngamma 中文");
        editor.replace_range(5..5, "XYZ").expect("edit");
        let stats = editor.document().stats();
        assert_eq!(stats.lines, 2);
        assert_eq!(stats.words, 4);
        assert_eq!(stats.chars, "alphaXYZ beta\ngamma 中文".chars().count());
        assert_eq!(stats.bytes, editor.document().len());
    }

    #[test]
    fn empty_document_stats() {
        let stats = Document::new().stats();
        assert_eq!(stats.bytes, 0);
        assert_eq!(stats.lines, 1);
        assert_eq!(stats.chars, 0);
        assert_eq!(stats.words, 0);
    }
}
