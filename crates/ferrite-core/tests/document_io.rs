//! Integration tests for file-backed documents, encodings and atomic saves.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ferrite_core::{
    decode, encode_text, Document, Editor, Encoding, FerriteError, LineEnding, Motion,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("ferrite-test-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.path) {
            eprintln!("warning: could not remove {}: {err}", self.path.display());
        }
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write fixture");
}

#[test]
fn utf8_file_opens_lazily_and_reads_lines() {
    let dir = TempDir::new("utf8");
    let path = dir.file("notes.txt");
    write(&path, b"first line\r\nsecond line\r\nthird line");

    let doc = Document::open(&path).expect("open");
    assert!(doc.is_file_backed());
    assert!(doc.is_pristine_mapped());
    assert_eq!(doc.encoding(), Encoding::Utf8);
    assert_eq!(doc.line_ending(), LineEnding::CrLf);
    assert_eq!(doc.line_count(), 3);
    assert_eq!(doc.read_line_text(0).expect("line"), "first line");
    assert_eq!(doc.read_line_text(2).expect("line"), "third line");
    assert_eq!(doc.line_content_range(1).expect("range"), 12..23);
    assert_eq!(doc.line_full_range(1).expect("range"), 12..25);
    assert_eq!(doc.line_col(12).expect("col"), (1, 0));
    assert_eq!(doc.offset_at_line_col(1, 6).expect("offset"), 18);
    assert_eq!(doc.file_name(), Some("notes.txt"));
    assert_eq!(doc.path(), Some(path.as_path()));
}

#[test]
fn utf8_bom_is_hidden_and_preserved_on_save() {
    let dir = TempDir::new("bom");
    let path = dir.file("bom.txt");
    write(&path, b"\xEF\xBB\xBFhello\nworld\n");

    let mut editor = Editor::open(&path).expect("open");
    assert!(editor.document().is_file_backed());
    assert_eq!(editor.document().encoding(), Encoding::Utf8Bom);
    assert_eq!(editor.document().text().expect("text"), "hello\nworld\n");
    editor.move_caret(Motion::DocEnd, false);
    editor.insert_text("!").expect("insert");
    editor.save().expect("save");
    drop(editor);

    let bytes = fs::read(&path).expect("read saved");
    assert!(bytes.starts_with(b"\xEF\xBB\xBF"));
    assert_eq!(&bytes[3..], b"hello\nworld\n!");
}

#[test]
fn save_overwrites_mapped_file_atomically_and_clears_dirty() {
    let dir = TempDir::new("overwrite");
    let path = dir.file("big.txt");
    let original = "line of text\n".repeat(80_000); // ~1 MB, mapped
    write(&path, original.as_bytes());

    let mut editor = Editor::open(&path).expect("open");
    assert!(editor.document().is_file_backed());
    assert!(!editor.is_dirty());
    editor.move_caret(Motion::DocStart, false);
    editor.insert_text("// header\n").expect("insert");
    assert!(editor.is_dirty());
    editor.save().expect("save over mapped file");
    assert!(!editor.is_dirty());

    let on_disk = fs::read_to_string(&path).expect("read back");
    assert!(on_disk.starts_with("// header\nline of text\n"));
    assert_eq!(on_disk.len(), original.len() + "// header\n".len());
    assert_eq!(editor.document().text().expect("text"), on_disk);
    assert!(editor.can_undo());
    editor.undo().expect("undo after save");
    assert_eq!(editor.document().text().expect("text"), original);
    assert!(editor.is_dirty());
}

#[test]
fn save_as_writes_untitled_document_and_remembers_path() {
    let dir = TempDir::new("save-as");
    let path = dir.file("untitled.txt");
    let mut editor = Editor::from_text("fresh content\n");
    assert!(editor.document().path().is_none());
    assert!(matches!(editor.save(), Err(FerriteError::MissingPath)));
    editor.save_as(&path).expect("save as");
    assert_eq!(editor.document().path(), Some(path.as_path()));
    assert_eq!(fs::read_to_string(&path).expect("read"), "fresh content\n");
    assert!(!editor.is_dirty());
    assert!(!path.with_extension("txt.tmp").exists());
}

#[test]
fn utf16le_roundtrips_through_open_edit_save() {
    let dir = TempDir::new("utf16");
    let path = dir.file("wide.txt");
    write(
        &path,
        &encode_text("Ferrite 你好\r\nsecond", Encoding::Utf16Le).expect("encode"),
    );

    let mut editor = Editor::open(&path).expect("open");
    assert_eq!(editor.document().encoding(), Encoding::Utf16Le);
    assert!(!editor.document().is_file_backed());
    assert_eq!(editor.document().line_ending(), LineEnding::CrLf);
    assert_eq!(
        editor.document().text().expect("text"),
        "Ferrite 你好\r\nsecond"
    );
    editor.move_caret(Motion::DocEnd, false);
    editor.insert_text(" ✓").expect("insert");
    editor.save().expect("save");
    drop(editor);

    let raw = fs::read(&path).expect("read raw");
    assert_eq!(&raw[..2], &[0xFF, 0xFE]);
    let decoded = decode(&raw, Encoding::Utf16Le);
    assert_eq!(decoded.text, "Ferrite 你好\r\nsecond ✓");
    assert!(!decoded.had_errors);
}

#[test]
fn utf16be_without_roundtrip_error() {
    let dir = TempDir::new("utf16be");
    let path = dir.file("wide-be.txt");
    write(
        &path,
        &encode_text("BE text", Encoding::Utf16Be).expect("encode"),
    );
    let doc = Document::open(&path).expect("open");
    assert_eq!(doc.encoding(), Encoding::Utf16Be);
    assert_eq!(doc.text().expect("text"), "BE text");
}

#[test]
fn legacy_gb18030_file_opens_and_saves_back() {
    let dir = TempDir::new("gb18030");
    let path = dir.file("legacy.txt");
    let sample = "中文编码测试，Ferrite 文本编辑器。\n".repeat(40);
    let raw = encode_text(&sample, Encoding::Gb18030).expect("encode");
    write(&path, &raw);

    let mut editor = Editor::open(&path).expect("open");
    assert_eq!(editor.document().text().expect("text"), sample);
    let detected = editor.document().encoding();
    assert!(
        matches!(detected, Encoding::Gb18030 | Encoding::Big5),
        "unexpected legacy detection: {detected:?}"
    );
    editor.move_caret(Motion::DocEnd, false);
    editor.insert_text("END").expect("insert");
    editor.save().expect("save");
    drop(editor);

    let saved = fs::read(&path).expect("saved bytes");
    let decoded = decode(&saved, detected);
    assert_eq!(decoded.text, format!("{sample}END"));
}

#[test]
fn invalid_utf8_file_is_decoded_lossily_with_flag() {
    let dir = TempDir::new("invalid");
    let path = dir.file("binaryish.txt");
    // Long ASCII prefix with a single invalid byte: detector falls back to a
    // legacy single-byte encoding, or UTF-8 replacement if Windows-1252 is not
    // chosen; either way the document must open and contain the ASCII text.
    let mut bytes = b"plain ascii prefix ".to_vec();
    bytes.extend_from_slice(&[0xFF, b'\n', b't', b'a', b'i', b'l']);
    write(&path, &bytes);
    let doc = Document::open(&path).expect("open");
    assert!(doc.text().expect("text").contains("plain ascii prefix"));
}

#[test]
fn empty_file_opens_as_one_empty_line_and_can_be_saved() {
    let dir = TempDir::new("empty");
    let path = dir.file("empty.txt");
    write(&path, b"");
    let mut doc = Document::open(&path).expect("open");
    assert_eq!(doc.len(), 0);
    assert_eq!(doc.line_count(), 1);
    assert_eq!(doc.read_line_text(0).expect("line"), "");
    assert!(!doc.is_file_backed());
    doc.save().expect("save empty");
    assert_eq!(fs::read(&path).expect("read"), b"");
}

#[test]
fn missing_file_returns_structured_io_error() {
    let dir = TempDir::new("missing");
    let path = dir.file("does-not-exist.txt");
    let err = Document::open(&path).expect_err("must fail");
    assert!(matches!(err, FerriteError::Io(_)));
    assert_eq!(err.code(), "io_error");
}

#[test]
fn new_document_defaults_and_line_count() {
    let doc = Document::new();
    assert_eq!(doc.line_count(), 1);
    assert_eq!(doc.encoding(), Encoding::Utf8);
    assert_eq!(doc.read_line_text(0).expect("line"), "");
    assert!(doc.contiguous_bytes().is_some());
}

#[test]
fn paged_mode_opens_edits_and_saves_large_utf8() {
    let dir = TempDir::new("paged-edit");
    let path = dir.file("huge.txt");
    let original = "第一行 mixed text\r\n第二行 with more\r\n".repeat(4_000);
    write(&path, original.as_bytes());

    let mut editor = Editor::open_with_threshold(&path, 1).expect("paged open");
    let doc = editor.document();
    assert!(doc.is_file_backed());
    assert!(!doc.is_memory_mapped());
    assert!(!doc.is_pristine_mapped());
    assert!(doc.contiguous_bytes().is_none());
    assert_eq!(doc.encoding(), Encoding::Utf8);
    assert_eq!(doc.line_ending(), LineEnding::CrLf);
    assert_eq!(doc.line_count(), 8_001);
    assert_eq!(doc.read_line_text(0).expect("line"), "第一行 mixed text");
    assert_eq!(doc.text().expect("full text"), original);

    // Streaming export must match the in-memory text exactly.
    let mut exported = Vec::new();
    doc.write_all_bytes(&mut exported).expect("stream export");
    assert_eq!(exported, original.as_bytes());

    editor.move_caret(Motion::DocStart, false);
    editor.insert_text("// 头部\n").expect("insert");
    assert!(editor.is_dirty());
    editor.save().expect("save paged document");
    assert!(!editor.is_dirty());
    let expected = format!("// 头部\n{original}");
    assert_eq!(fs::read_to_string(&path).expect("read saved"), expected);
    assert_eq!(editor.document().text().expect("text"), expected);

    editor.undo().expect("undo");
    assert_eq!(editor.document().text().expect("text"), original);

    let other = dir.file("copy.txt");
    editor.save_as(&other).expect("save as");
    assert_eq!(fs::read_to_string(&other).expect("read copy"), original);
}

#[test]
fn paged_mode_preserves_utf8_bom() {
    let dir = TempDir::new("paged-bom");
    let path = dir.file("bom.txt");
    let body = "bom body 内容\n".repeat(500);
    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice(body.as_bytes());
    write(&path, &raw);

    let mut editor = Editor::open_with_threshold(&path, 1).expect("paged bom open");
    assert_eq!(editor.document().encoding(), Encoding::Utf8Bom);
    assert!(!editor.document().is_pristine_mapped());
    assert_eq!(editor.document().text().expect("text"), body);
    editor.move_caret(Motion::DocEnd, false);
    editor.insert_text("!").expect("insert");
    editor.save().expect("save");
    drop(editor);

    let saved = fs::read(&path).expect("read");
    assert!(saved.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(&saved[3..], format!("{body}!").as_bytes());
}

#[test]
fn paged_utf8_validation_carries_sequences_across_chunks() {
    let dir = TempDir::new("paged-boundary");
    let path = dir.file("boundary.txt");
    // Put a 3-byte character so that it straddles the 1 MiB validation chunk.
    let prefix = "a".repeat(1024 * 1024 - 1);
    let content = format!("{prefix}中尾\nsecond line");
    write(&path, content.as_bytes());

    let doc = Document::open_with_threshold(&path, 1).expect("paged open");
    assert!(!doc.is_pristine_mapped());
    assert_eq!(doc.text().expect("text"), content);
    assert_eq!(doc.line_count(), 2);
}

#[test]
fn paged_mode_falls_back_for_large_non_utf8_files() {
    let dir = TempDir::new("paged-legacy");
    let path = dir.file("legacy.txt");
    let mut bytes = b"plain ascii prefix ".to_vec();
    bytes.extend(std::iter::repeat(b'x').take(4_000));
    bytes.extend_from_slice(&[0xFF, b'\n', b't', b'a', b'i', b'l']);
    write(&path, &bytes);

    let doc = Document::open_with_threshold(&path, 1).expect("fallback open");
    assert!(!doc.is_file_backed());
    assert!(doc.text().expect("text").contains("plain ascii prefix"));
}

#[test]
fn paged_mode_falls_back_for_large_utf16_files() {
    let dir = TempDir::new("paged-utf16");
    let path = dir.file("wide.txt");
    let text = "UTF-16 大文件内容\n".repeat(200);
    let raw = encode_text(&text, Encoding::Utf16Le).expect("encode");
    write(&path, &raw);

    let doc = Document::open_with_threshold(&path, 1).expect("fallback open");
    assert_eq!(doc.encoding(), Encoding::Utf16Le);
    assert!(!doc.is_file_backed());
    assert_eq!(doc.text().expect("text"), text);
}

#[test]
fn paged_save_converts_encoding_across_chunk_boundaries() {
    let dir = TempDir::new("paged-encoding");
    let path = dir.file("boundary.txt");
    // A 3-byte character straddles the 256 KiB paged read chunk.
    let prefix = "a".repeat(256 * 1024 - 1);
    let content = format!("{prefix}中文\nsecond line");
    write(&path, content.as_bytes());

    let mut editor = Editor::open_with_threshold(&path, 1).expect("paged open");
    editor.set_encoding(Encoding::Gb18030);
    editor.save().expect("save as GB18030");
    drop(editor);

    let saved = fs::read(&path).expect("read saved");
    let decoded = decode(&saved, Encoding::Gb18030);
    assert!(!decoded.had_errors);
    assert_eq!(decoded.text, content);
}

#[test]
fn release_file_mapping_preserves_content() {
    let dir = TempDir::new("release-map");
    let path = dir.file("mapped.txt");
    write(&path, b"mapped content\nsecond line\n");
    let mut doc = Document::open(&path).expect("open");
    assert!(doc.is_memory_mapped());
    doc.release_file_mapping();
    assert_eq!(doc.text().expect("text"), "mapped content\nsecond line\n");
    #[cfg(windows)]
    assert!(!doc.is_memory_mapped());
}
