//! Read-only hexadecimal and binary (bit) view for non-text files.
//!
//! Like UltraEdit's hex mode, arbitrary files can be inspected byte by byte
//! without decoding them as text. The view is virtualised: only the bytes of
//! the visible rows are read from the file, so opening a multi-gigabyte binary
//! stays cheap. Editing is intentionally read-only; the file can be switched
//! back to text mode from the View menu.

use std::fmt::Write as _;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, Align2, FontId, Key, Rect, Sense, Stroke};
use ferrite_core::Editor;

use crate::app::FerriteApp;

/// Number of bytes inspected when deciding whether a file is binary.
const BINARY_PROBE_BYTES: u64 = 8192;

/// How bytes are presented by [`BinaryView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryMode {
    /// Classic hex dump: 16 bytes per row with offset and ASCII preview.
    Hex,
    /// Each byte expanded to eight bits.
    Binary,
}

impl BinaryMode {
    /// Stable key stored in the session snapshot.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Binary => "binary",
        }
    }

    /// Parses a session key back into a mode.
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "hex" => Some(Self::Hex),
            "binary" => Some(Self::Binary),
            _ => None,
        }
    }

    /// Label used in the status bar and View menu.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hex => "十六进制视图 (Hex)",
            Self::Binary => "二进制视图 (Bits)",
        }
    }
}

/// Read-only byte buffer backing a hex/binary tab.
#[derive(Debug)]
pub(crate) struct BinaryView {
    /// File on disk this view is showing.
    pub(crate) path: PathBuf,
    file: File,
    /// File length in bytes.
    pub(crate) len: u64,
    /// Current presentation mode.
    pub(crate) mode: BinaryMode,
    /// Index of the first visible row.
    pub(crate) scroll_row: u64,
}

impl BinaryView {
    /// Opens `path` for read-only hexadecimal/binary inspection.
    ///
    /// # Errors
    ///
    /// Returns any filesystem error from opening or statting the file.
    pub(crate) fn open(path: &Path, mode: BinaryMode) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            path: path.to_path_buf(),
            file,
            len,
            mode,
            scroll_row: 0,
        })
    }

    /// Reads up to `len` bytes starting at `offset`, stopping at end of file.
    fn read_range(&self, offset: u64, len: usize) -> Vec<u8> {
        if len == 0 || offset >= self.len {
            return Vec::new();
        }
        let available = usize::try_from(self.len - offset).unwrap_or(usize::MAX);
        let want = len.min(available);
        let mut buffer = vec![0u8; want];
        let mut filled = 0usize;
        while filled < want {
            match read_at(
                &self.file,
                offset.saturating_add(filled as u64),
                &mut buffer[filled..],
            ) {
                Ok(0) | Err(_) => break,
                Ok(read) => filled += read,
            }
        }
        buffer.truncate(filled);
        buffer
    }
}

#[cfg(windows)]
fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buffer, offset)
}

#[cfg(unix)]
fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buffer, offset)
}

/// Returns `true` when the file at `path` should open in hex/binary mode.
pub(crate) fn looks_binary_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    let probe_len = metadata.len().min(BINARY_PROBE_BYTES) as usize;
    let mut probe = vec![0u8; probe_len];
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut filled = 0usize;
    while filled < probe_len {
        match std::io::Read::read(&mut file, &mut probe[filled..]) {
            Ok(0) | Err(_) => break,
            Ok(read) => filled += read,
        }
    }
    probe.truncate(filled);
    looks_binary_bytes(&probe)
}

/// Content heuristic used to route unsupported files to hex/binary mode.
///
/// UTF-16 BOM files are text and stay on the decoding path. A NUL byte or a
/// significant share of non-printable control bytes indicates binary data;
/// legacy CJK encodings only use bytes above `0x7F` and are not misclassified.
pub(crate) fn looks_binary_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if bytes.contains(&0) {
        return true;
    }
    let sample = &bytes[..bytes.len().min(4096)];
    if sample.is_empty() {
        return false;
    }
    let suspicious = sample
        .iter()
        .filter(|&&byte| byte < 0x09 || (0x0E..0x20).contains(&byte) || byte == 0x7F)
        .count();
    suspicious * 100 > sample.len() * 10
}

/// Character-column layout of one hex/binary row, shared by painting and hit
/// testing so hovered bytes always line up with the painted glyphs.
#[derive(Debug, Clone, Copy)]
struct BinaryRowLayout {
    mode: BinaryMode,
    cols: usize,
    addr_digits: usize,
    base: usize,
    byte_width: usize,
    stride: usize,
    gap_after: usize,
    gap_extra: usize,
    ascii_start: usize,
}

impl BinaryRowLayout {
    fn new(mode: BinaryMode, cols: usize, addr_digits: usize) -> Self {
        let (byte_width, gap_after, gap_extra) = match mode {
            BinaryMode::Hex => (2, 8, usize::from(cols > 8)),
            BinaryMode::Binary => (8, 4, usize::from(cols > 4)),
        };
        let base = addr_digits + 2;
        let bytes_end = base + cols * byte_width + cols.saturating_sub(1) + gap_extra;
        Self {
            mode,
            cols,
            addr_digits,
            base,
            byte_width,
            stride: byte_width + 1,
            gap_after,
            gap_extra,
            ascii_start: bytes_end + 3,
        }
    }

    fn byte_start(&self, column: usize) -> usize {
        self.base
            + column * self.stride
            + usize::from(self.gap_extra > 0 && column >= self.gap_after)
    }

    fn format_header(&self) -> String {
        let mut out = format!("{:>width$}  ", "OFFSET", width = self.addr_digits);
        for column in 0..self.cols {
            if column > 0 {
                out.push(' ');
                if self.gap_extra > 0 && column == self.gap_after {
                    out.push(' ');
                }
            }
            if self.mode == BinaryMode::Hex {
                let _ = write!(out, "{column:02X}");
            } else {
                let _ = write!(out, "{column:^width$}", width = self.byte_width);
            }
        }
        while out.len() < self.ascii_start {
            out.push(' ');
        }
        out.push_str("ASCII");
        out
    }

    fn format_row(&self, offset: u64, bytes: &[u8]) -> String {
        let mut out = format!("{:0>width$X}  ", offset, width = self.addr_digits);
        for column in 0..self.cols {
            if column > 0 {
                out.push(' ');
                if self.gap_extra > 0 && column == self.gap_after {
                    out.push(' ');
                }
            }
            match bytes.get(column) {
                Some(&byte) if self.mode == BinaryMode::Hex => {
                    let _ = write!(out, "{byte:02X}");
                }
                Some(&byte) => {
                    for bit in (0..8).rev() {
                        out.push(if byte & (1 << bit) != 0 { '1' } else { '0' });
                    }
                }
                None => out.extend(std::iter::repeat_n(' ', self.byte_width)),
            }
        }
        debug_assert_eq!(out.len(), self.ascii_start - 3);
        out.push_str("  |");
        for column in 0..self.cols {
            out.push(
                bytes
                    .get(column)
                    .map(|&byte| ascii_preview(byte))
                    .unwrap_or(' '),
            );
        }
        out.push('|');
        out
    }

    /// Maps a character column within the row to the byte index under it.
    fn byte_at_column(&self, column: isize) -> Option<usize> {
        if column < 0 {
            return None;
        }
        let column = column as usize;
        if (self.ascii_start..self.ascii_start + self.cols).contains(&column) {
            return Some(column - self.ascii_start);
        }
        (0..self.cols).find(|&c| {
            let start = self.byte_start(c);
            (start..start + self.byte_width).contains(&column)
        })
    }
}

fn ascii_preview(byte: u8) -> char {
    if (0x20..=0x7E).contains(&byte) {
        char::from(byte)
    } else {
        '.'
    }
}

/// Formats one byte in every representation shown in the status hint.
fn describe_byte(offset: u64, byte: u8) -> String {
    format!(
        "偏移 0x{offset:08X}  十六进制 0x{byte:02X}  十进制 {byte:>3}  二进制 {byte:08b}  ASCII '{}'",
        ascii_preview(byte)
    )
}

impl FerriteApp {
    /// Switches the active tab to hexadecimal or binary view.
    ///
    /// Text tabs must be saved first so the view always matches the bytes on
    /// disk. Switching between Hex and Bits keeps the current scroll row.
    pub(crate) fn switch_active_to_binary_mode(&mut self, mode: BinaryMode) {
        let Some(index) = self.tabs.get(self.active).map(|_| self.active) else {
            return;
        };
        if let Some(binary) = self.tabs[index].binary.as_mut() {
            if binary.mode != mode {
                binary.mode = mode;
                self.status_message = format!("{}（只读）", mode.label());
            }
            return;
        }
        if self.tabs[index].editor.is_dirty() {
            self.status_message =
                "当前文档有未保存修改，请先保存后再切换到十六进制/二进制视图".to_owned();
            return;
        }
        let Some(path) = self.tabs[index]
            .editor
            .document()
            .path()
            .map(Path::to_path_buf)
        else {
            self.status_message = "未命名文档尚未保存，不能切换到十六进制/二进制视图".to_owned();
            return;
        };
        match BinaryView::open(&path, mode) {
            Ok(view) => {
                let tab = &mut self.tabs[index];
                tab.set_binary_view(view);
                tab.disk_stamp = crate::tabs::FileStamp::read(&path);
                tab.disk_missing = false;
                self.status_message = format!("{}（只读）", mode.label());
            }
            Err(err) => {
                self.status_message = format!("打开二进制视图失败：{err}");
            }
        }
    }

    /// Switches a binary/hex tab back to the normal text editor.
    pub(crate) fn switch_active_to_text_mode(&mut self) {
        let Some(index) = self.tabs.get(self.active).map(|_| self.active) else {
            return;
        };
        let Some(path) = self.tabs[index]
            .binary
            .as_ref()
            .map(|binary| binary.path.clone())
        else {
            return;
        };
        let mut editor =
            match Editor::open_with_threshold(&path, self.config.large_file_threshold_bytes) {
                Ok(editor) => editor,
                Err(err) => {
                    self.status_message = format!("以文本模式打开失败：{}（{}）", err, err.code());
                    return;
                }
            };
        let language_id = self.detect_language(&path);
        crate::app::apply_language_profile(
            &self.registry,
            self.config.tab_width,
            &mut editor,
            &language_id,
        );
        let tab = &mut self.tabs[index];
        tab.clear_binary_view(editor);
        tab.language_id = language_id;
        tab.disk_stamp = crate::tabs::FileStamp::read(&path);
        tab.disk_missing = false;
        self.status_message = "已切换到文本视图".to_owned();
    }

    /// Removes every carriage return (`\r`) from the active text document.
    ///
    /// CRLF is stored as two characters. Removing CR alone converts CRLF line
    /// endings to LF while preserving the line feeds, matching Notepad++'s
    /// extended replace of `\r`. The whole operation is one undo step.
    pub(crate) fn remove_carriage_returns(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.binary.is_some() {
            self.status_message = "二进制视图不支持文本替换".to_owned();
            return;
        }
        let options = ferrite_core::SearchOptions {
            case_sensitive: true,
            extended: true,
            ..ferrite_core::SearchOptions::default()
        };
        match ferrite_core::replace_all(&mut tab.editor, r"\r", "", &options) {
            Ok(report) if report.replaced > 0 => {
                tab.column = None;
                if tab.editor.document().line_ending() == ferrite_core::LineEnding::CrLf {
                    tab.editor
                        .document_mut()
                        .set_line_ending(ferrite_core::LineEnding::Lf);
                }
                self.status_message =
                    format!("已删除 {} 个回车符 (CR)，保留换行符 (LF)", report.replaced);
            }
            Ok(_) => {
                self.status_message = "当前文档没有可删除的回车符 (\\r)".to_owned();
            }
            Err(err) => {
                self.status_message = format!("删除回车符失败：{}（{}）", err, err.code());
            }
        }
    }

    /// Draws the read-only hex/binary view for the tab at `tab_index`.
    pub(crate) fn show_binary_view_at(
        &mut self,
        ui: &mut egui::Ui,
        tab_index: usize,
        view_id: egui::Id,
    ) {
        let palette = self.palette;
        let (allocated, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
        let rect = allocated.rect;
        painter.rect_filled(rect, 0.0, palette.bg);
        if rect.width() <= 2.0 || rect.height() <= 2.0 {
            return;
        }
        let response = ui.interact(rect, view_id, Sense::hover());
        let hovered = response.hovered();
        let font_id = FontId::monospace(self.config.font_size.max(11.0));
        let (space_w, row_height) = ui.ctx().fonts(|fonts| {
            (
                fonts.glyph_width(&font_id, 'M').max(1.0),
                fonts.row_height(&font_id).max(1.0) + 4.0,
            )
        });
        let header_height = row_height;
        let footer_height = 24.0;
        let rows_top = rect.top() + header_height + 4.0;
        let content_bottom = (rect.bottom() - footer_height).max(rows_top + row_height);
        let visible_rows = (((content_bottom - rows_top) / row_height).floor() as usize).max(1);

        let mode = {
            let Some(binary) = self.tabs.get(tab_index).and_then(|tab| tab.binary.as_ref()) else {
                return;
            };
            binary.mode
        };
        let cols = match mode {
            BinaryMode::Hex => {
                if rect.width() < 640.0 {
                    8
                } else {
                    16
                }
            }
            BinaryMode::Binary => {
                if rect.width() < 560.0 {
                    4
                } else {
                    8
                }
            }
        };
        let (len, total_rows) = {
            let Some(binary) = self
                .tabs
                .get_mut(tab_index)
                .and_then(|tab| tab.binary.as_mut())
            else {
                return;
            };
            let total_rows = if binary.len == 0 {
                0
            } else {
                binary.len.div_ceil(cols as u64)
            };
            let max_scroll = total_rows.saturating_sub(visible_rows as u64);
            if hovered {
                let delta = ui.input(|input| input.smooth_scroll_delta.y);
                if delta != 0.0 {
                    let rows = (delta / row_height).round() as i64;
                    let next = if rows >= 0 {
                        binary.scroll_row.saturating_sub(rows as u64)
                    } else {
                        binary.scroll_row.saturating_add(rows.unsigned_abs())
                    };
                    binary.scroll_row = next.min(max_scroll);
                }
                let (page_down, page_up, home, end, down, up) = ui.input(|input| {
                    (
                        input.key_pressed(Key::PageDown),
                        input.key_pressed(Key::PageUp),
                        input.key_pressed(Key::Home),
                        input.key_pressed(Key::End),
                        input.key_pressed(Key::ArrowDown),
                        input.key_pressed(Key::ArrowUp),
                    )
                });
                let step = visible_rows.saturating_sub(1).max(1) as u64;
                if page_down {
                    binary.scroll_row = binary.scroll_row.saturating_add(step);
                }
                if page_up {
                    binary.scroll_row = binary.scroll_row.saturating_sub(step);
                }
                if down {
                    binary.scroll_row = binary.scroll_row.saturating_add(1);
                }
                if up {
                    binary.scroll_row = binary.scroll_row.saturating_sub(1);
                }
                if home {
                    binary.scroll_row = 0;
                }
                if end {
                    binary.scroll_row = max_scroll;
                }
                binary.scroll_row = binary.scroll_row.min(max_scroll);
            }
            (binary.len, total_rows)
        };
        let scroll_row = self
            .tabs
            .get(tab_index)
            .and_then(|tab| tab.binary.as_ref())
            .map(|binary| binary.scroll_row)
            .unwrap_or(0);
        let addr_digits = format!("{:X}", len.saturating_sub(1)).len().max(8);
        let layout = BinaryRowLayout::new(mode, cols, addr_digits);
        let text_left = rect.left() + 12.0;

        // Header row.
        painter.text(
            pos2(text_left, rect.top() + 4.0),
            Align2::LEFT_TOP,
            layout.format_header(),
            font_id.clone(),
            palette.line_number,
        );

        let pointer = ui.input(|input| input.pointer.interact_pos());
        let mut hover_text: Option<String> = None;
        let hovered_cell = pointer.and_then(|pos| {
            if !rect.contains(pos) || pos.y < rows_top || pos.y >= content_bottom {
                return None;
            }
            let row_in_view = ((pos.y - rows_top) / row_height).floor() as u64;
            let row = scroll_row.checked_add(row_in_view)?;
            if row >= total_rows {
                return None;
            }
            let char_col = ((pos.x - text_left) / space_w).floor() as isize;
            let column = layout.byte_at_column(char_col)?;
            Some((row, column))
        });

        if let Some(binary) = self.tabs.get(tab_index).and_then(|tab| tab.binary.as_ref()) {
            for row_in_view in 0..visible_rows {
                let row = scroll_row.saturating_add(row_in_view as u64);
                if row >= total_rows {
                    break;
                }
                let offset = row.saturating_mul(cols as u64);
                let bytes = binary.read_range(offset, cols);
                if bytes.is_empty() {
                    break;
                }
                let y = rows_top + row_in_view as f32 * row_height;
                if let Some((hovered_row, column)) = hovered_cell {
                    if hovered_row == row && column < bytes.len() {
                        let start = layout.byte_start(column) as f32;
                        let cell = Rect::from_min_size(
                            pos2(text_left + start * space_w, y),
                            egui::vec2(layout.byte_width as f32 * space_w, row_height),
                        );
                        painter.rect_filled(cell, 2.0, palette.selection);
                        let ascii_cell = Rect::from_min_size(
                            pos2(
                                text_left + (layout.ascii_start + column) as f32 * space_w,
                                y,
                            ),
                            egui::vec2(space_w, row_height),
                        );
                        painter.rect_filled(ascii_cell, 2.0, palette.selection);
                        hover_text = Some(describe_byte(offset + column as u64, bytes[column]));
                    }
                }
                painter.text(
                    pos2(text_left, y),
                    Align2::LEFT_TOP,
                    layout.format_row(offset, &bytes),
                    font_id.clone(),
                    palette.fg,
                );
            }
        } else {
            return;
        }

        if len == 0 {
            painter.text(
                pos2(text_left, rows_top),
                Align2::LEFT_TOP,
                "空文件（0 字节）",
                FontId::proportional(self.config.font_size.max(12.0)),
                palette.tab_inactive_fg,
            );
        }

        // Vertical scrollbar indicator (read-only, wheel/keys drive scrolling).
        if total_rows > visible_rows as u64 {
            let track = Rect::from_min_max(
                pos2(rect.right() - 10.0, rows_top),
                pos2(rect.right() - 4.0, content_bottom),
            );
            painter.rect_filled(track, 3.0, palette.hover_bg);
            let ratio = visible_rows as f32 / total_rows as f32;
            let thumb_height = (track.height() * ratio).clamp(24.0, track.height());
            let travel = (track.height() - thumb_height).max(0.0);
            let progress = if total_rows > visible_rows as u64 {
                scroll_row as f32 / (total_rows - visible_rows as u64) as f32
            } else {
                0.0
            };
            let thumb = Rect::from_min_size(
                pos2(track.left(), track.top() + travel * progress),
                egui::vec2(track.width(), thumb_height),
            );
            painter.rect_filled(thumb, 3.0, palette.line_number.gamma_multiply(0.7));
        }

        // Footer: byte under the pointer, or usage hint.
        painter.hline(
            rect.x_range(),
            content_bottom + 0.5,
            Stroke::new(1.0_f32, palette.separator),
        );
        let footer = hover_text.unwrap_or_else(|| {
            format!(
                "{} · 只读 · {} 字节 · 滚轮 / PageUp / PageDown / 方向键滚动 · 视图菜单可切换 Hex / Bits / 文本",
                mode.label(),
                len
            )
        });
        painter.text(
            pos2(rect.left() + 12.0, content_bottom + 5.0),
            Align2::LEFT_TOP,
            footer,
            FontId::proportional(12.0),
            palette.tab_inactive_fg,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_detection_flags_controls_and_nul_but_keeps_text() {
        assert!(looks_binary_bytes(b"MZ\x90\x00\x03\x00\x00\x00"));
        assert!(looks_binary_bytes(b"hello\x00world"));
        assert!(looks_binary_bytes(&[0x01; 40]));
        assert!(!looks_binary_bytes(b"plain text\nsecond line\r\n"));
        assert!(!looks_binary_bytes("中文 UTF-8 文本".as_bytes()));
        // UTF-16 BOM files stay on the decoding path.
        assert!(!looks_binary_bytes(&[0xFF, 0xFE, b'a', 0, b'b', 0]));
        assert!(!looks_binary_bytes(b""));
    }

    #[test]
    fn hex_and_binary_rows_align_offsets_bytes_and_ascii() {
        let hex = BinaryRowLayout::new(BinaryMode::Hex, 16, 8);
        let row = hex.format_row(0x10, b"AB\x00\xff");
        assert!(row.starts_with("00000010  41 42 00 FF"));
        assert_eq!(row.len(), hex.ascii_start + 16 + 1);
        assert_eq!(hex.byte_at_column(hex.byte_start(0) as isize), Some(0));
        assert_eq!(
            hex.byte_at_column((hex.byte_start(1) + 1) as isize),
            Some(1)
        );
        assert_eq!(hex.byte_at_column(hex.ascii_start as isize + 3), Some(3));

        let bits = BinaryRowLayout::new(BinaryMode::Binary, 8, 8);
        let row = bits.format_row(0, &[0x41, 0x01]);
        assert!(row.starts_with("00000000  01000001 00000001"));
        assert_eq!(row.len(), bits.ascii_start + 8 + 1);
        assert_eq!(bits.byte_at_column(bits.byte_start(1) as isize), Some(1));
        assert_eq!(
            describe_byte(0x12, 0x41),
            "偏移 0x00000012  十六进制 0x41  十进制  65  二进制 01000001  ASCII 'A'"
        );
    }

    #[test]
    fn mode_keys_round_trip() {
        assert_eq!(BinaryMode::from_key("hex"), Some(BinaryMode::Hex));
        assert_eq!(BinaryMode::from_key("binary"), Some(BinaryMode::Binary));
        assert_eq!(BinaryMode::from_key("text"), None);
        assert_eq!(BinaryMode::Hex.key(), "hex");
    }
}
