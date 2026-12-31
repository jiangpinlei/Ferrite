//! Hexadecimal and binary (bit) view for non-text files.
//!
//! Like UltraEdit's hex mode, arbitrary files can be inspected and patched
//! byte by byte without decoding them as text. The view is virtualised: only
//! the bytes of the visible rows are read from the file, so opening a
//! multi-gigabyte binary stays cheap. Edits live in a sparse in-memory overlay
//! (`offset -> byte`) and are written back with positioned writes on save, so
//! memory use is proportional to the number of edited bytes, never file size.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use eframe::egui::{self, pos2, Align2, Event, FontId, Key, Rect, Sense, Stroke};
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

/// Selected byte and, in Bits mode, the selected bit (`0` = LSB, `7` = MSB).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BinaryCursor {
    offset: u64,
    bit: Option<u8>,
}

/// Sparse edited-byte overlay over the file-backed byte buffer.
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
    /// Edited bytes that differ from the file on disk.
    patches: BTreeMap<u64, u8>,
    dirty: bool,
    selected: Option<BinaryCursor>,
    /// High nibble of the byte currently being typed in Hex mode.
    pending_nibble: Option<(u64, u8)>,
    /// Pointer grab offset inside the vertical scrollbar thumb while dragging.
    scroll_drag: Option<f32>,
    /// Fractional wheel delta carried across frames for smooth scrolling.
    scroll_accum: f32,
}

impl BinaryView {
    /// Opens `path` for hexadecimal/binary inspection and editing.
    ///
    /// The file is only read lazily; editing never loads the whole file.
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
            patches: BTreeMap::new(),
            dirty: false,
            selected: None,
            pending_nibble: None,
            scroll_drag: None,
            scroll_accum: 0.0,
        })
    }

    /// Whether there are unsaved byte edits.
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Number of bytes changed relative to the file on disk.
    pub(crate) fn patch_count(&self) -> usize {
        self.patches.len()
    }

    /// Reads up to `len` bytes starting at `offset`, stopping at end of file.
    /// Edited bytes are overlaid so the visible rows always show pending edits.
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
        if !self.patches.is_empty() && !buffer.is_empty() {
            let end = offset.saturating_add(buffer.len() as u64);
            for (&position, &value) in self.patches.range(offset..end) {
                if let Some(slot) = position
                    .checked_sub(offset)
                    .and_then(|i| usize::try_from(i).ok())
                {
                    if let Some(byte) = buffer.get_mut(slot) {
                        *byte = value;
                    }
                }
            }
        }
        buffer
    }

    /// Reads the current (possibly edited) value of one byte, or the on-disk
    /// original when it is not patched.
    fn byte_at(&self, offset: u64) -> Option<u8> {
        if offset >= self.len {
            return None;
        }
        if let Some(&value) = self.patches.get(&offset) {
            return Some(value);
        }
        let mut buffer = [0u8; 1];
        match read_at(&self.file, offset, &mut buffer) {
            Ok(1) => Some(buffer[0]),
            _ => None,
        }
    }

    /// Records `value` at `offset`. Returns `true` when the edit changed the
    /// byte relative to the previous overlay state.
    fn set_byte(&mut self, offset: u64, value: u8) -> bool {
        if offset >= self.len {
            return false;
        }
        let previous = self.byte_at(offset);
        if previous == Some(value) {
            return false;
        }
        // Drop the patch when the value matches the original disk byte again,
        // keeping the overlay minimal and the dirty flag accurate.
        let mut original = [0u8; 1];
        let disk_value = match read_at(&self.file, offset, &mut original) {
            Ok(1) => Some(original[0]),
            _ => None,
        };
        if disk_value == Some(value) {
            self.patches.remove(&offset);
        } else {
            self.patches.insert(offset, value);
        }
        self.dirty = !self.patches.is_empty();
        true
    }

    /// Applies one hexadecimal digit to the selected byte. The first digit
    /// edits the high nibble and waits for the low nibble; the second finishes
    /// the byte and advances to the next one.
    fn type_hex_digit(&mut self, digit: u8) -> Option<String> {
        let cursor = self.selected?;
        let offset = cursor.offset;
        let old = self.byte_at(offset)?;
        if let Some((pending_offset, high)) = self.pending_nibble {
            if pending_offset == offset {
                let value = (high << 4) | digit;
                if self.set_byte(offset, value) || self.byte_at(offset) == Some(value) {
                    self.pending_nibble = None;
                    if offset.saturating_add(1) < self.len {
                        self.selected = Some(BinaryCursor {
                            offset: offset + 1,
                            bit: None,
                        });
                    }
                }
                return Some(format!(
                    "偏移 0x{offset:08X} 已改为 0x{value:02X}（待保存 {} 字节）",
                    self.patches.len()
                ));
            }
        }
        let value = (digit << 4) | (old & 0x0F);
        self.set_byte(offset, value);
        self.pending_nibble = Some((offset, digit));
        Some(format!(
            "偏移 0x{offset:08X} 高半字节改为 {digit:X}（继续输入低半字节）"
        ))
    }

    /// Sets/clears the selected bit in Bits mode.
    fn type_bit(&mut self, bit_value: u8) -> Option<String> {
        let cursor = self.selected?;
        let bit = cursor.bit?;
        let offset = cursor.offset;
        let old = self.byte_at(offset)?;
        let mask = 1u8 << bit;
        let value = if bit_value != 0 {
            old | mask
        } else {
            old & !mask
        };
        if self.set_byte(offset, value) {
            return Some(format!(
                "偏移 0x{offset:08X} 第 {bit} 位设为 {bit_value}，当前字节 0x{value:02X}（待保存 {} 字节）",
                self.patches.len()
            ));
        }
        None
    }

    /// Writes all patched bytes back to disk using positioned writes. Only
    /// modified ranges are touched; the rest of the file is left untouched.
    fn save(&mut self) -> io::Result<usize> {
        if self.patches.is_empty() {
            self.dirty = false;
            return Ok(0);
        }
        let count = self.patches.len();
        let mut file = OpenOptions::new().write(true).open(&self.path)?;
        let mut iter = self.patches.iter().peekable();
        while let Some((&start, &first)) = iter.next() {
            let mut buffer = vec![first];
            let mut next_offset = start.saturating_add(1);
            while let Some(&(&offset, &value)) = iter.peek() {
                if offset == next_offset {
                    buffer.push(value);
                    next_offset = next_offset.saturating_add(1);
                    iter.next();
                } else {
                    break;
                }
            }
            file.seek(SeekFrom::Start(start))?;
            file.write_all(&buffer)?;
        }
        file.flush()?;
        self.patches.clear();
        self.dirty = false;
        self.pending_nibble = None;
        // Reopen the read handle so subsequent reads see the saved contents.
        self.file = File::open(&self.path)?;
        self.len = self.file.metadata()?.len();
        Ok(count)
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

    /// Maps a character column within the row to the byte index and, in Bits
    /// mode on the bit area, the bit number (`0` = LSB, `7` = MSB).
    fn cell_at_column(&self, column: isize) -> Option<(usize, Option<u8>)> {
        if column < 0 {
            return None;
        }
        let column = column as usize;
        if (self.ascii_start..self.ascii_start + self.cols).contains(&column) {
            return Some((column - self.ascii_start, None));
        }
        (0..self.cols).find_map(|c| {
            let start = self.byte_start(c);
            if (start..start + self.byte_width).contains(&column) {
                let bit = if self.mode == BinaryMode::Binary {
                    Some((self.byte_width - 1 - (column - start)) as u8)
                } else {
                    None
                };
                Some((c, bit))
            } else {
                None
            }
        })
    }

    /// Maps a character column within the row to the byte index under it.
    #[cfg(test)]
    fn byte_at_column(&self, column: isize) -> Option<usize> {
        self.cell_at_column(column).map(|(byte, _)| byte)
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

/// Resolved geometry of the binary view's vertical scrollbar.
#[derive(Debug, Clone, Copy)]
struct BinaryScrollbar {
    track: Rect,
    thumb: Rect,
    max_scroll: u64,
    travel: f32,
}

/// Computes the scrollbar track/thumb for the binary view. Returns `None`
/// when every row already fits in the viewport.
fn binary_scrollbar_geometry(
    viewport_right: f32,
    top: f32,
    bottom: f32,
    visible_rows: usize,
    total_rows: u64,
    scroll_row: u64,
) -> Option<BinaryScrollbar> {
    if total_rows <= visible_rows as u64 || bottom <= top {
        return None;
    }
    let track = Rect::from_min_max(
        pos2(viewport_right - 16.0, top),
        pos2(viewport_right - 2.0, bottom),
    );
    let track_height = track.height();
    let ratio = visible_rows as f32 / total_rows as f32;
    let thumb_height = (track_height * ratio).clamp(24.0_f32.min(track_height), track_height);
    let travel = (track_height - thumb_height).max(0.0);
    let max_scroll = total_rows.saturating_sub(visible_rows as u64);
    let progress = if max_scroll > 0 {
        (scroll_row as f32 / max_scroll as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb = Rect::from_min_size(
        pos2(track.left() + 3.0, track.top() + travel * progress),
        egui::vec2((track.width() - 6.0).max(4.0), thumb_height),
    );
    Some(BinaryScrollbar {
        track,
        thumb,
        max_scroll,
        travel,
    })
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
                binary.pending_nibble = None;
                if mode == BinaryMode::Hex {
                    if let Some(cursor) = binary.selected.as_mut() {
                        cursor.bit = None;
                    }
                }
                self.status_message = mode.label().to_owned();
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
                self.status_message = mode.label().to_owned();
            }
            Err(err) => {
                self.status_message = format!("打开二进制视图失败：{err}");
            }
        }
    }

    /// Saves pending byte edits in the binary tab `id`. Only changed ranges
    /// are written, so this stays O(number of edits) even for huge files.
    pub(crate) fn save_binary_tab(&mut self, id: u64) -> bool {
        let Some(index) = self.tab_index(id) else {
            return false;
        };
        let Some(path) = self.tabs[index]
            .binary
            .as_ref()
            .map(|binary| binary.path.clone())
        else {
            return false;
        };
        let Some(binary) = self.tabs[index].binary.as_mut() else {
            return false;
        };
        match binary.save() {
            Ok(0) => {
                self.status_message = "没有需要保存的修改".to_owned();
                true
            }
            Ok(count) => {
                let tab = &mut self.tabs[index];
                tab.disk_stamp = crate::tabs::FileStamp::read(&path);
                tab.disk_missing = false;
                self.status_message = format!("已保存 {}（写入 {count} 字节修改）", path.display());
                true
            }
            Err(err) => {
                self.status_message = format!("保存二进制文件失败：{err}");
                false
            }
        }
    }

    /// Switches a binary/hex tab back to the normal text editor.
    pub(crate) fn switch_active_to_text_mode(&mut self) {
        let Some(index) = self.tabs.get(self.active).map(|_| self.active) else {
            return;
        };
        if self.tabs[index]
            .binary
            .as_ref()
            .is_some_and(BinaryView::is_dirty)
        {
            self.status_message =
                "二进制视图有未保存修改，请先 Ctrl+S 保存或重新加载后再切换回文本视图".to_owned();
            return;
        }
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

    /// Draws the editable hex/binary view for the tab at `tab_index`.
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
        let response = ui.interact(rect, view_id, Sense::click());
        if response.clicked() {
            response.request_focus();
        }
        let hovered = response.hovered();
        let focused = response.has_focus();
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

        let (mode, len) = {
            let Some(binary) = self.tabs.get(tab_index).and_then(|tab| tab.binary.as_ref()) else {
                return;
            };
            (binary.mode, binary.len)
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
        let total_rows = if len == 0 {
            0
        } else {
            len.div_ceil(cols as u64)
        };
        let max_scroll = total_rows.saturating_sub(visible_rows as u64);
        let addr_digits = format!("{:X}", len.saturating_sub(1)).len().max(8);
        let layout = BinaryRowLayout::new(mode, cols, addr_digits);
        let text_left = rect.left() + 12.0;
        let pointer = ui.input(|input| input.pointer.interact_pos());
        let scroll_track_hit = if total_rows > visible_rows as u64 {
            Some(Rect::from_min_max(
                pos2(rect.right() - 16.0, rows_top),
                pos2(rect.right() - 2.0, content_bottom),
            ))
        } else {
            None
        };
        let pointer_over_scrollbar =
            pointer.is_some_and(|pos| scroll_track_hit.is_some_and(|track| track.contains(pos)));

        let mut pending_status: Option<String> = None;
        {
            let Some(binary) = self
                .tabs
                .get_mut(tab_index)
                .and_then(|tab| tab.binary.as_mut())
            else {
                return;
            };
            if hovered {
                let delta = ui.input(|input| input.smooth_scroll_delta.y);
                if delta != 0.0 {
                    binary.scroll_accum += delta;
                    let rows = (binary.scroll_accum / row_height).trunc() as i64;
                    if rows != 0 {
                        binary.scroll_accum -= rows as f32 * row_height;
                        binary.scroll_row = if rows > 0 {
                            binary.scroll_row.saturating_sub(rows as u64)
                        } else {
                            binary.scroll_row.saturating_add(rows.unsigned_abs())
                        };
                    }
                }
            }
            if hovered || focused {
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

            // Vertical scrollbar: click track to jump, drag thumb to scrub.
            let (pointer_down, pointer_pressed) = ui.input(|input| {
                (
                    input.pointer.primary_down(),
                    input.pointer.primary_pressed(),
                )
            });
            if let Some(bar) = binary_scrollbar_geometry(
                rect.right(),
                rows_top,
                content_bottom,
                visible_rows,
                total_rows,
                binary.scroll_row,
            ) {
                if pointer_pressed {
                    if let Some(pos) = pointer.filter(|pos| bar.track.contains(*pos)) {
                        if bar.thumb.contains(pos) {
                            binary.scroll_drag = Some(pos.y - bar.thumb.top());
                        } else {
                            let grab = bar.thumb.height() * 0.5;
                            binary.scroll_drag = Some(grab);
                            let top = (pos.y - bar.track.top() - grab).clamp(0.0, bar.travel);
                            binary.scroll_row = if bar.travel > 0.0 {
                                ((top / bar.travel) * bar.max_scroll as f32).round() as u64
                            } else {
                                0
                            };
                        }
                    }
                } else if pointer_down {
                    if let (Some(grab), Some(pos)) = (binary.scroll_drag, pointer) {
                        let top = (pos.y - bar.track.top() - grab).clamp(0.0, bar.travel);
                        binary.scroll_row = if bar.travel > 0.0 {
                            ((top / bar.travel) * bar.max_scroll as f32).round() as u64
                        } else {
                            0
                        };
                    }
                }
                if !pointer_down {
                    binary.scroll_drag = None;
                }
                binary.scroll_row = binary.scroll_row.min(bar.max_scroll);
            } else {
                binary.scroll_drag = None;
            }

            // Mouse click selects the byte (and bit, in Bits mode) under it.
            if response.clicked() && !pointer_over_scrollbar {
                if let Some(pos) = response.interact_pointer_pos() {
                    if rect.contains(pos) && pos.y >= rows_top && pos.y < content_bottom {
                        let row_in_view = ((pos.y - rows_top) / row_height).floor() as u64;
                        if let Some(row) = binary.scroll_row.checked_add(row_in_view) {
                            let char_col = ((pos.x - text_left) / space_w).floor() as isize;
                            if row < total_rows {
                                if let Some((column, bit)) = layout.cell_at_column(char_col) {
                                    if let Some(offset) = row
                                        .checked_mul(cols as u64)
                                        .and_then(|base| base.checked_add(column as u64))
                                    {
                                        if offset < binary.len {
                                            let bit = if binary.mode == BinaryMode::Binary {
                                                bit.or(Some(7))
                                            } else {
                                                None
                                            };
                                            binary.selected = Some(BinaryCursor { offset, bit });
                                            binary.pending_nibble = None;
                                            pending_status = Some(match bit {
                                                Some(bit) => format!(
                                                    "已选中偏移 0x{offset:08X} 第 {bit} 位（按 0/1 修改）"
                                                ),
                                                None => format!(
                                                    "已选中偏移 0x{offset:08X}（输入 0-9/A-F 修改）"
                                                ),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Keyboard editing: Hex digits overwrite nibbles; 0/1 set bits.
            if focused {
                let plain = ui.input(|input| {
                    !input.modifiers.command && !input.modifiers.ctrl && !input.modifiers.alt
                });
                let events = ui.input(|input| input.events.clone());
                for event in events {
                    match event {
                        Event::Key {
                            key: Key::Escape,
                            pressed: true,
                            ..
                        } => {
                            binary.pending_nibble = None;
                        }
                        Event::Text(text) if plain => {
                            let mut chars = text.chars();
                            let (Some(ch), None) = (chars.next(), chars.next()) else {
                                continue;
                            };
                            if binary.mode == BinaryMode::Hex {
                                if let Some(digit) = ch.to_digit(16) {
                                    if binary.selected.is_none() {
                                        pending_status =
                                            Some("请先点击选中要修改的字节".to_owned());
                                    } else {
                                        pending_status = binary.type_hex_digit(digit as u8);
                                    }
                                }
                            } else if ch == '0' || ch == '1' {
                                if binary.selected.is_none() {
                                    pending_status = Some("请先点击选中要修改的位".to_owned());
                                } else {
                                    pending_status = binary.type_bit(u8::from(ch == '1'));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if let Some(message) = pending_status {
            self.status_message = message;
        }

        let (scroll_row, selected, dirty, patch_count, dragging_scroll) = self
            .tabs
            .get(tab_index)
            .and_then(|tab| tab.binary.as_ref())
            .map(|binary| {
                (
                    binary.scroll_row,
                    binary.selected,
                    binary.is_dirty(),
                    binary.patch_count(),
                    binary.scroll_drag.is_some(),
                )
            })
            .unwrap_or((0, None, false, 0, false));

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
            if pointer_over_scrollbar
                || !rect.contains(pos)
                || pos.y < rows_top
                || pos.y >= content_bottom
            {
                return None;
            }
            let row_in_view = ((pos.y - rows_top) / row_height).floor() as u64;
            let row = scroll_row.checked_add(row_in_view)?;
            if row >= total_rows {
                return None;
            }
            let char_col = ((pos.x - text_left) / space_w).floor() as isize;
            let (column, _) = layout.cell_at_column(char_col)?;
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
                if let Some(cursor) = selected {
                    if cursor.offset >= offset
                        && cursor.offset < offset.saturating_add(bytes.len() as u64)
                    {
                        let column = (cursor.offset - offset) as usize;
                        let start = layout.byte_start(column) as f32;
                        let (cell_x, cell_w) = match (layout.mode, cursor.bit) {
                            (BinaryMode::Binary, Some(bit)) => {
                                let bit_column =
                                    layout.byte_width.saturating_sub(1) as u8 - bit.min(7);
                                (text_left + (start + bit_column as f32) * space_w, space_w)
                            }
                            _ => (
                                text_left + start * space_w,
                                layout.byte_width as f32 * space_w,
                            ),
                        };
                        let cursor_cell =
                            Rect::from_min_size(pos2(cell_x, y), egui::vec2(cell_w, row_height));
                        painter.rect_filled(cursor_cell, 2.0, palette.accent.gamma_multiply(0.35));
                        let ascii_cell = Rect::from_min_size(
                            pos2(
                                text_left + (layout.ascii_start + column) as f32 * space_w,
                                y,
                            ),
                            egui::vec2(space_w, row_height),
                        );
                        painter.rect_filled(ascii_cell, 2.0, palette.accent.gamma_multiply(0.25));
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

        // Vertical scrollbar: clickable track and draggable thumb.
        if let Some(bar) = binary_scrollbar_geometry(
            rect.right(),
            rows_top,
            content_bottom,
            visible_rows,
            total_rows,
            scroll_row,
        ) {
            let track_hovered = pointer_over_scrollbar;
            let track_color = if track_hovered || dragging_scroll {
                palette.hover_bg
            } else {
                palette.hover_bg.gamma_multiply(0.45)
            };
            painter.rect_filled(bar.track, 4.0, track_color);
            let thumb_color = if dragging_scroll {
                palette.accent
            } else if track_hovered {
                palette.line_number
            } else {
                palette.line_number.gamma_multiply(0.8)
            };
            painter.rect_filled(bar.thumb, 4.0, thumb_color);
        }

        // Footer: byte under the pointer, or editing hint and dirty state.
        painter.hline(
            rect.x_range(),
            content_bottom + 0.5,
            Stroke::new(1.0_f32, palette.separator),
        );
        let footer = hover_text.unwrap_or_else(|| {
            let state = if dirty {
                format!("● 有未保存修改（{patch_count} 字节）")
            } else {
                "无未保存修改".to_owned()
            };
            format!(
                "{} · {} · {} 字节 · 点击选中：Hex 输入 0-9/A-F，Bits 点击位后按 0/1 · Ctrl+S 保存",
                mode.label(),
                state,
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
    fn scrollbar_thumb_tracks_top_bottom_and_clamps_overscroll() {
        assert!(binary_scrollbar_geometry(800.0, 0.0, 100.0, 20, 20, 0).is_none());
        let top = binary_scrollbar_geometry(800.0, 0.0, 100.0, 20, 80, 0).expect("top");
        let mid = binary_scrollbar_geometry(800.0, 0.0, 100.0, 20, 80, 30).expect("mid");
        let bottom = binary_scrollbar_geometry(800.0, 0.0, 100.0, 20, 80, 60).expect("bottom");
        let clamped = binary_scrollbar_geometry(800.0, 0.0, 100.0, 20, 80, 500).expect("clamped");
        assert_eq!(top.thumb.top(), top.track.top());
        assert!(mid.thumb.top() > top.thumb.top() && mid.thumb.top() < bottom.thumb.top());
        assert!((bottom.thumb.bottom() - bottom.track.bottom()).abs() < 0.01);
        assert!((clamped.thumb.top() - bottom.thumb.top()).abs() < 0.01);
        assert_eq!(top.max_scroll, 60);
    }

    #[test]
    fn mode_keys_round_trip() {
        assert_eq!(BinaryMode::from_key("hex"), Some(BinaryMode::Hex));
        assert_eq!(BinaryMode::from_key("binary"), Some(BinaryMode::Binary));
        assert_eq!(BinaryMode::from_key("text"), None);
        assert_eq!(BinaryMode::Hex.key(), "hex");
    }

    #[test]
    fn edits_are_sparse_overlaid_and_written_back() {
        let dir =
            std::env::temp_dir().join(format!("ferrite-binary-view-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("sample.bin");
        std::fs::write(&path, [0x00, 0x01, 0x02, 0x80]).expect("write sample");
        let mut view = BinaryView::open(&path, BinaryMode::Hex).expect("open view");
        assert!(!view.is_dirty());

        // Two hex digits overwrite one byte; selection advances afterwards.
        view.selected = Some(BinaryCursor {
            offset: 1,
            bit: None,
        });
        view.type_hex_digit(0xA);
        assert!(view.is_dirty());
        assert_eq!(view.byte_at(1), Some(0xA1));
        view.type_hex_digit(0xB);
        assert_eq!(view.byte_at(1), Some(0xAB));
        assert_eq!(
            view.selected,
            Some(BinaryCursor {
                offset: 2,
                bit: None,
            })
        );
        assert_eq!(view.patch_count(), 1);
        assert_eq!(view.read_range(0, 4), vec![0x00, 0xAB, 0x02, 0x80]);

        // Bits mode clears bit 7 of byte 3 (0x80 -> 0x00).
        view.selected = Some(BinaryCursor {
            offset: 3,
            bit: Some(7),
        });
        view.type_bit(0);
        assert_eq!(view.byte_at(3), Some(0x00));
        assert_eq!(view.patch_count(), 2);

        assert_eq!(view.save().expect("save patches"), 2);
        assert!(!view.is_dirty());
        assert_eq!(view.patch_count(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), vec![0x00, 0xAB, 0x02, 0x00]);
        assert_eq!(view.read_range(0, 4), vec![0x00, 0xAB, 0x02, 0x00]);

        // Writing the original value back clears the overlay and dirty flag.
        view.selected = Some(BinaryCursor {
            offset: 1,
            bit: None,
        });
        view.type_hex_digit(0xA);
        view.type_hex_digit(0xB);
        assert_eq!(view.patch_count(), 0);
        assert!(!view.is_dirty());

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
